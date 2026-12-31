//! Projects: which one a command works on, what its `p.toml` says about `p check`, all projects of
//! a repository, and `p new`.

use p_checker::{CheckReport, Verdict};
use p_driver::{
    CheckCliOptions, CompileOptions, MemHost, compile, foreign_rs_files, parse_check_args,
    project_file, run_cli, with_project_settings,
};
use p_project::setting_names;

/// A model of one file. `body` is what its only machine does at the start.
fn model(body: &str) -> String {
    format!(
        "machine Main {{ start state S {{ entry {{ {body} }} }} }}
test tc {{ system {{ Main }}; main Main; }}"
    )
}

fn toml(name: &str) -> String {
    format!("[project]\nname = \"{name}\"\n")
}

fn host_in(cwd: &str, files: &[(&str, &str)]) -> MemHost {
    let mut host = MemHost::new();
    host.cwd = cwd.to_string();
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

/// The reports of a `p check --json`.
fn reports(host: &mut MemHost, args: &[&str]) -> (i32, Vec<CheckReport>) {
    let args = [&["check", "--json"], args].concat();
    let rc = p(host, &args);
    let mut document: serde_json::Value = serde_json::from_str(&host.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}{}", host.stdout, host.stderr));
    let reports = document["reports"].take();
    (rc, serde_json::from_value(reports).unwrap())
}

/// The options for a command line.
#[track_caller]
fn options(args: &[&str]) -> CheckCliOptions {
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    parse_check_args(&args).unwrap().unwrap()
}

/// The files of the project that a command without a name takes in `cwd`, or the errors.
fn found(cwd: &str, files: &[(&str, &str)]) -> Result<Vec<String>, Vec<String>> {
    loaded(&host_in(cwd, files), &CompileOptions::default())
}

fn loaded(host: &MemHost, opts: &CompileOptions) -> Result<Vec<String>, Vec<String>> {
    let out = compile(host, opts);
    match out.project {
        Some(project) => Ok(project.p_files),
        None => Err(out.diagnostics.iter().map(|d| d.message.clone()).collect()),
    }
}

// ---- Which project ------------------------------------------------------------------------------

#[test]
fn finds_the_project_of_the_folder_or_of_one_above() {
    let ok = model("");
    let files = [
        ("/repo/p.toml", &*toml("outer")),
        ("/repo/src/Outer.p", &ok),
        ("/repo/inner/p.toml", &toml("inner")),
        ("/repo/inner/src/deep/Inner.p", &ok),
        ("/repo/other/notes.txt", ""),
        ("/elsewhere/notes.txt", ""),
    ];
    let outer = Ok(vec!["/repo/src/Outer.p".to_string()]);
    let inner = Ok(vec!["/repo/inner/src/deep/Inner.p".to_string()]);
    for (cwd, expected) in [
        ("/repo", &outer),
        ("/repo/src", &outer),
        ("/repo/other", &outer),
        ("/repo/inner", &inner),
        ("/repo/inner/src/deep", &inner),
    ] {
        assert_eq!(&found(cwd, &files), expected, "{cwd}");
    }
    let mut host = host_in("/elsewhere", &files);
    assert_eq!(p(&mut host, &["compile"]), 1);
    assert_eq!(
        host.stderr,
        "error[P0002]: no p.toml here or in a folder above\n  = help: name a project or .p files, \
         or create a project with `p new`\n"
    );
}

#[test]
fn a_pproj_counts_only_in_the_folder_itself() {
    let ok = model("");
    let pproj =
        |file: &str| format!("<Project><InputFiles><PFile>{file}</PFile></InputFiles></Project>");
    let (a, b) = (pproj("A.p"), pproj("B.p"));
    let all = [
        ("/w/A.pproj", &*a),
        ("/w/A.p", &ok),
        ("/w/sub/notes.txt", ""),
        ("/w/p.toml", &toml("w")),
        ("/w/src/T.p", &ok),
        ("/w/B.pproj", &b),
        ("/w/B.p", &ok),
    ];
    let a = Ok(vec!["/w/A.p".to_string()]);
    assert_eq!(found("/w", &all[..3]), a);
    let none = Err(vec!["no p.toml here or in a folder above".to_string()]);
    assert_eq!(found("/w/sub", &all[..3]), none);
    // A hidden file is no second project, and a folder is no project file.
    let hidden = [("/w/.old.pproj", &*b), ("/w/.old/x.pproj", &b)];
    assert_eq!(found("/w", &[&all[..3], &hidden].concat()), a);
    assert_eq!(found("/w", &hidden), none);
    let folder = [("/w/p.toml/notes.txt", "")];
    assert_eq!(found("/w", &[&all[..3], &folder].concat()), a);
    // The `p.toml` wins.
    assert_eq!(found("/w", &all[..5]), Ok(vec!["/w/src/T.p".to_string()]));
    // Two of them, and no `p.toml`.
    let two = [&all[..3], &all[5..]].concat();
    let many = "'/w' has 2 .pproj files; name the one that you want";
    assert_eq!(found("/w", &two), Err(vec![many.to_string()]));
    let named = CompileOptions {
        pproj: Some("A.pproj".to_string()),
        ..CompileOptions::default()
    };
    assert_eq!(loaded(&host_in("/w", &two), &named), a);
}

#[test]
fn a_project_can_be_named_in_three_ways() {
    let ok = model("");
    let files = [
        ("/w/lock/p.toml", &*toml("lock")),
        ("/w/lock/src/Lock.p", &ok),
        (
            "/w/old/Old.pproj",
            "<Project><InputFiles><PFile>.</PFile></InputFiles></Project>",
        ),
        ("/w/old/Old.p", &ok),
        ("/w/empty/notes.txt", ""),
    ];
    let host = host_in("/w", &files);
    let named = |path: &str| {
        let opts = CompileOptions {
            pproj: Some(path.to_string()),
            ..CompileOptions::default()
        };
        loaded(&host, &opts)
    };
    for path in ["lock", "lock/", "./lock", "/w/lock", "lock/p.toml"] {
        assert_eq!(
            named(path),
            Ok(vec!["/w/lock/src/Lock.p".to_string()]),
            "{path}"
        );
    }
    for path in ["old", "old/Old.pproj"] {
        assert_eq!(named(path), Ok(vec!["/w/old/Old.p".to_string()]), "{path}");
    }
    let error = |path: &str| named(path).unwrap_err().join("\n");
    assert_eq!(error("empty"), "no p.toml in 'empty'");
    assert_eq!(
        error("empty/notes.txt"),
        "'empty/notes.txt' is no project: name a p.toml, its folder or a .pproj"
    );
    assert!(error("nowhere").contains("nowhere"));
}

#[test]
fn a_project_has_the_files_of_its_folders() {
    let ok = model("");
    let files = [
        ("/w/p.toml", &*toml("w")),
        ("/w/src/B.p", "event eB;"),
        ("/w/src/A.p", "event eA;"),
        ("/w/src/deep/C.p", "event eC;"),
        ("/w/src/.hidden.p", "nonsense"),
        ("/w/src/readme.md", "nonsense"),
        (
            "/w/spec/S.p",
            "spec S observes eA { start state T { ignore eA; } }",
        ),
        ("/w/test/T.p", &ok),
        ("/w/foreign/F.rs", "fn main() {}"),
        ("/w/docs/Draft.p", "nonsense"),
    ];
    let files_of = |more: &[(&str, &str)]| found("/w", &[&files[..], more].concat()).unwrap();
    let expected = [
        "/w/src/A.p",
        "/w/src/B.p",
        "/w/src/deep/C.p",
        "/w/spec/S.p",
        "/w/test/T.p",
    ];
    assert_eq!(files_of(&[]), expected);
    let host = host_in("/w/src", &files);
    let opts = CompileOptions::default();
    assert_eq!(foreign_rs_files(&host, &opts), ["/w/foreign/F.rs"]);
    assert_eq!(project_file(&host, &opts).as_deref(), Some("/w/p.toml"));

    // Not every folder has to be there.
    assert!(found("/w", &[files[0], files[7]]).is_ok());
    let none = "the project 'w' has no .p file in src/, spec/ or test/";
    assert_eq!(found("/w", &files[..1]), Err(vec![none.to_string()]));
}

#[test]
fn a_file_next_to_the_project_file_is_noticed() {
    let ok = model("");
    let files = [
        ("/w/p.toml", &*toml("w")),
        ("/w/src/A.p", &ok),
        ("/w/Loose.p", "nonsense"),
        ("/w/.hidden.p", "nonsense"),
        ("/w/Folder.p/notes.txt", ""),
    ];
    let warning = "warning[P0006]: '/w/Loose.p' is not in src/, spec/ or test/, so it does not \
                   belong to the project\n";
    let mut host = host_in("/w", &files);
    assert_eq!(p(&mut host, &["compile"]), 0);
    assert_eq!(host.stderr, warning);
    for args in [&["check"][..], &["check", "--json"], &["check", "--all"]] {
        host.add_file("/w/p.toml", toml("w") + "[workspace]\nprojects = [\".\"]");
        assert_eq!(p(&mut host, args), 0, "{args:?}: {}", host.stderr);
        assert_eq!(host.stderr, warning, "{args:?}");
    }

    let mut host = host_in("/w", &[files[0], files[2]]);
    assert_eq!(p(&mut host, &["compile"]), 1);
    let help = "  = help: move 'Loose.p' there\n";
    assert!(host.stderr.ends_with(help), "{}", host.stderr);
}

#[test]
fn a_word_of_p_is_no_name_of_a_project() {
    let ok = model("");
    let files = [("/w/p.toml", &*toml("state")), ("/w/src/A.p", &ok)];
    let mut host = host_in("/w", &files);
    for command in ["compile", "check"] {
        assert_eq!(p(&mut host, &[command]), 1);
        let text = "error[P0005]: 'state' is a word of P, so it cannot be the name of a project\n  \
                    --> /w/p.toml:2:8\n";
        assert!(host.stderr.starts_with(text), "{}", host.stderr);
    }
}

// ---- The arguments ------------------------------------------------------------------------------

#[test]
fn all_commands_take_a_project_or_files_in_the_same_way() {
    let ok = model("");
    let files = [
        ("/w/lock/p.toml", &*toml("lock")),
        ("/w/lock/src/Lock.p", &ok),
        ("/w/a/A.p", &ok),
        ("/w/B.p", "event eB;"),
    ];
    let mut host = host_in("/w", &files);
    let commands: [&[&str]; 3] = [
        &["compile"],
        &["check", "-s", "1"],
        &["export", "--rust", "-o", "/out"],
    ];
    for command in commands {
        let mut run = |args: &[&str]| {
            let rc = p(&mut host, &[command, args].concat());
            (rc, host.stderr.clone())
        };
        for good in [
            &["lock"][..],
            &["lock/p.toml"],
            &["--project", "lock"],
            &["--pproj", "lock"],
            &["-pp", "lock/p.toml"],
            &["a/A.p"],
            &["a/A.p", "B.p"],
            &["B.p", "-pf", "a"],
            &["--pfiles", "a/A.p", "B.p"],
        ] {
            assert_eq!(run(good), (0, String::new()), "{command:?} {good:?}");
        }
        let both = "error: name a project or .p files, not both\n";
        for (bad, message) in [
            (&["lock", "a/A.p"][..], both),
            (&["a/A.p", "--project", "lock"], both),
            (&["lock", "-pf", "B.p"], both),
            (&["lock", "a"], "error: two projects: 'lock' and 'a'\n"),
            (
                &["-pp", "a", "lock"],
                "error: two projects: 'a' and 'lock'\n",
            ),
            (
                &["--project"],
                "error: --project requires a path argument\n",
            ),
            (&["-pp", "--json"], "error: -pp requires a path argument\n"),
            (
                &["--pfiles"],
                "error: --pfiles requires at least one file or directory path\n",
            ),
            (
                &["-pf", "--json"],
                "error: -pf requires at least one file or directory path\n",
            ),
            (&["--nonsense"], "error: unrecognized option '--nonsense'\n"),
        ] {
            assert_eq!(run(bad), (2, message.to_string()), "{command:?} {bad:?}");
        }
    }
}

/// The runner of Rust code asks for these files. Whether the others are allowed is said elsewhere.
#[test]
fn a_file_in_another_language_does_not_hide_the_rust_files() {
    let files = [
        ("/w/p.toml", &*toml("w")),
        ("/w/src/M.p", &model("")),
        ("/w/foreign/F.rs", ""),
        ("/w/foreign/F.java", ""),
    ];
    let host = host_in("/w", &files);
    let found = foreign_rs_files(&host, &CompileOptions::default());
    assert_eq!(found, ["/w/foreign/F.rs"]);
}

// ---- The settings -------------------------------------------------------------------------------

/// A project `w` in `/w` with one file and these settings.
fn with_settings(settings: &str, model: &str) -> MemHost {
    let toml = format!("{}{settings}", toml("w"));
    host_in("/w", &[("/w/p.toml", &toml), ("/w/src/M.p", model)])
}

/// The options that `p check` uses with these settings and arguments, written out.
#[track_caller]
fn used(settings: &str, args: &[&str]) -> String {
    let mut host = with_settings(settings, &model(""));
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    let args = with_project_settings(&args, &mut host).unwrap_or_else(|rc| {
        panic!("{rc}: {}", host.stderr);
    });
    let mut opts = parse_check_args(&args).unwrap().unwrap();
    opts.profile = None;
    format!("{opts:?}")
}

fn written(args: &[&str]) -> String {
    format!("{:?}", options(args))
}

/// Each setting with a value that is not the default, and the options that it stands for.
const EACH_SETTING: [(&str, &str, &[&str]); 20] = [
    ("default-buffer", "\"bag\"", &["--default-buffer", "bag"]),
    ("dpor", "true", &["--dpor"]),
    ("exact-state", "true", &["--exact-state"]),
    ("invariants", "true", &["--invariants"]),
    ("jobs", "3", &["-j", "3"]),
    ("liveness", "false", &["--no-liveness"]),
    ("liveness-threshold", "55", &["--liveness-threshold", "55"]),
    ("max-depth", "44", &["--max-depth", "44"]),
    ("max-queue-size", "6", &["--max-queue-size", "6"]),
    ("max-states", "77", &["--max-states", "77"]),
    ("max-steps", "[20, 30]", &["--max-steps", "20,30"]),
    ("mode", "\"iddfs\"", &["--mode", "iddfs"]),
    ("scalarset", "true", &["--scalarset"]),
    ("schedules", "9", &["-s", "9"]),
    ("seed", "123", &["--seed", "123"]),
    ("shrink", "false", &["--no-shrink"]),
    ("strategy", "\"pct:5\"", &["--strategy", "pct:5"]),
    ("strict-lints", "true", &["--strict-lints"]),
    ("symmetry", "true", &["--symmetry"]),
    ("timeout", "2.5", &["--timeout", "2.5"]),
];

#[test]
fn each_setting_is_an_option_of_the_command() {
    let names: Vec<&str> = EACH_SETTING.iter().map(|(name, ..)| *name).collect();
    assert_eq!(names, setting_names().collect::<Vec<_>>());
    let plain = written(&[]);
    assert_eq!(used("", &[]), plain);
    for (name, value, same) in EACH_SETTING {
        let line = format!("{name} = {value}");
        assert_eq!(
            used(&format!("[check]\n{line}"), &[]),
            written(same),
            "{line}"
        );
        assert_ne!(written(same), plain, "{line}");
        // From a profile, only if the command asks for it.
        let in_profile = format!("[check.ci]\n{line}");
        assert_eq!(
            used(&in_profile, &["--profile", "ci"]),
            written(same),
            "{line}"
        );
        assert_eq!(used(&in_profile, &[]), plain, "{line}");
    }
}

#[test]
fn a_switch_can_be_set_back() {
    for name in [
        "dpor",
        "exact-state",
        "invariants",
        "liveness",
        "scalarset",
        "shrink",
        "strict-lints",
        "symmetry",
    ] {
        let (on, off) = (format!("--{name}"), format!("--no-{name}"));
        let plain = written(&[]);
        let is_on = written(&[&on]) == plain;
        assert_eq!(written(&[&off]) == plain, !is_on, "{name}");
        for (first, value, last) in [(&on, "true", &off), (&off, "false", &on)] {
            let last_wins = written(&[last]);
            assert_eq!(written(&[first, last]), last_wins, "{first} {last}");
            let setting = format!("[check]\n{name} = {value}");
            assert_eq!(used(&setting, &[last]), last_wins, "{setting} {last}");
            let other = value != "true";
            let both = format!("{setting}\n[check.ci]\n{name} = {other}");
            assert_eq!(used(&both, &["--profile", "ci"]), last_wins, "{both}");
        }
    }
    let args = ["--no-mode".to_string()];
    let error = parse_check_args(&args).unwrap_err();
    assert_eq!(error, "unrecognized option '--no-mode'");
}

/// The random and the exhaustive search each have their own options.
#[test]
fn some_switches_count_for_both_kinds_of_search() {
    let used = |args: &[&str]| {
        let opts = options(args);
        let (random, all) = (opts.config, opts.explicit);
        [
            (random.shrink_bug_trace, all.shrink_bug_trace),
            (random.fail_on_blocking_lints, all.fail_on_blocking_lints),
            (random.invariants, all.invariants),
        ]
    };
    let (on, off) = ((true, true), (false, false));
    assert_eq!(used(&[]), [on, off, off]);
    assert_eq!(used(&["--no-shrink"]), [off, off, off]);
    assert_eq!(used(&["--strict-lints"]), [on, on, off]);
    assert_eq!(used(&["--invariants"]), [on, off, on]);
}

#[test]
fn the_command_line_wins() {
    let settings = "[check]\nschedules = 7\nseed = 5\n[check.ci]\nschedules = 9";
    assert_eq!(used(settings, &[]), written(&["-s", "7", "--seed", "5"]));
    let ci = ["--profile", "ci"];
    assert_eq!(used(settings, &ci), written(&["-s", "9", "--seed", "5"]));
    let more = [&ci[..], &["-s", "3"]].concat();
    assert_eq!(used(settings, &more), written(&["-s", "3", "--seed", "5"]));

    let mut host = with_settings(settings, &model(""));
    for (args, schedules) in [(&[][..], 7), (&ci, 9), (&more, 3)] {
        let (rc, reports) = reports(&mut host, args);
        assert_eq!(rc, 0);
        assert_eq!(reports[0].schedules_explored, schedules);
        assert_eq!(reports[0].project.as_deref(), Some("w"));
    }
    // Loose files belong to no project.
    let (_, reports) = reports(&mut host, &["src/M.p"]);
    assert_eq!(
        (reports[0].schedules_explored, &reports[0].project),
        (100, &None)
    );
}

#[test]
fn every_report_names_the_project() {
    let ok = model("");
    let only_machine = "machine M { start state S { } }";
    for (text, args, verdict) in [
        (&*ok, &[][..], Verdict::Pass),
        (&ok, &["--mode", "pex"], Verdict::Pass),
        (&ok, &["--mode", "feedbackpct"], Verdict::Pass),
        (&model("assert false;"), &[], Verdict::Bug),
        (only_machine, &[], Verdict::NoTests),
        ("machine {", &[], Verdict::NotRun),
        (&ok, &["-tc", "nope"], Verdict::NotRun),
    ] {
        let mut host = with_settings("", text);
        let (_, reports) = reports(&mut host, args);
        assert_eq!(reports.len(), 1);
        let found = (reports[0].verdict, reports[0].project.as_deref());
        assert_eq!(found, (verdict, Some("w")), "{text} {args:?}");
    }
}

#[test]
fn a_reduction_asks_for_an_exhaustive_search() {
    for (settings, args, mode) in [
        ("", &[][..], "bugfinding"),
        ("", &["--dpor"], "pex"),
        ("", &["--symmetry"], "pex"),
        ("", &["--scalarset"], "pex"),
        ("", &["--exact-state"], "bugfinding"),
        ("", &["--dpor", "--no-dpor"], "bugfinding"),
        ("", &["--bfs", "--dpor"], "bfs"),
        ("", &["--dpor", "--iddfs"], "iddfs"),
        ("", &["--dpor", "--mode", "bugfinding"], "bugfinding"),
        ("", &["--mode", "bugfinding", "--dpor"], "pex"),
        // Only a reduction that comes after the mode asks for another one.
        (
            "dpor = true",
            &["--mode", "bugfinding", "--no-symmetry"],
            "bugfinding",
        ),
        (
            "dpor = true",
            &["--mode", "bugfinding", "--invariants"],
            "bugfinding",
        ),
        ("", &["--mode", "PEX"], "pex"),
        ("dpor = true", &[], "pex"),
        ("dpor = true", &["--mode", "bugfinding"], "bugfinding"),
        ("dpor = true", &["--no-dpor"], "bugfinding"),
        ("mode = \"bugfinding\"", &["--dpor"], "pex"),
        ("mode = \"auto\"", &["--dpor"], "auto"),
        // A replay runs one schedule, whatever the project searches with.
        ("mode = \"pex\"", &["--strategy", "replay:5"], "bugfinding"),
        ("", &["--strategy", "replay:5", "--bfs"], "bugfinding"),
    ] {
        let used = used(&format!("[check]\n{settings}"), args);
        let expected = format!(" mode: \"{mode}\"");
        assert!(used.contains(&expected), "{settings} {args:?}: {used}");
    }
}

#[test]
fn wrong_values_are_shown_in_the_project_file() {
    let settings = "[check]
mode = \"pexx\"
strategy = \"luck\"
schedules = 0
[check.ci]
default-buffer = \"stack\"
";
    let mut host = with_settings(settings, &model(""));
    let mistakes = |host: &mut MemHost, args: &[&str]| -> Vec<String> {
        assert_eq!(p(host, args), 1);
        assert_eq!(host.stdout, "");
        let places = host.stderr.lines().filter(|line| line.contains("-->"));
        places.map(|line| line.trim().to_string()).collect()
    };
    let of_check = [
        "--> /w/p.toml:4:8",
        "--> /w/p.toml:6:13",
        "--> /w/p.toml:5:12",
    ];
    assert_eq!(mistakes(&mut host, &["check"]), of_check);
    let text = "error[P0005]: unsupported --mode 'pexx' (supported: bugfinding, pex, bfs, iddfs, \
                auto, feedbackpct)\n";
    assert!(host.stderr.starts_with(text), "{}", host.stderr);
    let with_profile = [&of_check[..], &["--> /w/p.toml:8:18"]].concat();
    assert_eq!(
        mistakes(&mut host, &["check", "--profile", "ci"]),
        with_profile
    );

    // As in every other report about something that did not run.
    let (rc, reports) = reports(&mut host, &[]);
    assert_eq!((rc, reports.len()), (1, 1));
    assert_eq!(reports[0].verdict, Verdict::NotRun);
    let codes: Vec<_> = (reports[0].lints.iter())
        .map(|lint| lint.code.as_deref())
        .collect();
    assert_eq!(codes, [Some("P0005"); 3]);
    // The other commands do not read them.
    assert_eq!(p(&mut host, &["compile"]), 0);

    // Wrong only together: both are right alone.
    let mut host = with_settings("[check]\ninvariants = true", &model(""));
    assert_eq!(p(&mut host, &["check", "--mode", "feedbackpct"]), 2);
    let text = "error: --invariants does not work with --mode feedbackpct";
    assert!(host.stderr.starts_with(text), "{}", host.stderr);
}

#[test]
fn an_unknown_profile_is_an_error() {
    let ok = model("");
    for (settings, message) in [
        ("", "project 'w' has no profile 'nope'; its p.toml has none"),
        (
            "[check.ci]\n[check.deep]",
            "project 'w' has no profile 'nope'; it has ci, deep",
        ),
    ] {
        let mut host = with_settings(settings, &ok);
        assert_eq!(p(&mut host, &["check", "--profile", "nope"]), 2);
        assert_eq!(host.stderr, format!("error: {message}\n"));
    }
    let pproj = "<Project><InputFiles><PFile>.</PFile></InputFiles></Project>";
    let mut host = host_in("/w", &[("/w/M.p", &ok), ("/w/W.pproj", pproj)]);
    for args in [
        &["check", "--profile", "ci"][..],
        &["check", "--profile", "ci", "M.p"],
    ] {
        assert_eq!(p(&mut host, args), 2);
        assert_eq!(
            host.stderr,
            "error: --profile needs a project with a p.toml\n"
        );
    }
    assert_eq!(p(&mut host, &["check", "--profile"]), 2);
    assert_eq!(host.stderr, "error: --profile requires a name\n");
}

/// The line with the replay has the options that this project needs, and running it finds the same
/// bug.
#[test]
fn a_replay_works_with_the_settings_of_the_project() {
    // The bug needs a bag. The invariant changes nothing, but the replay has to look the same.
    let model = "event eA: int;
machine Main {
    var last: int;
    start state S {
        entry { send this, eA, 1; send this, eA, 2; send this, eA, 3; }
        on eA do (n: int) { assert n == last + 1, \"out of order\"; last = n; }
    }
}
invariant small: forall (m: Main) :: m.last < 5;
test tc { system { Main }; main Main; }";
    let bag = "default-buffer = \"bag\"";
    for (settings, args, options) in [
        (
            "".to_string(),
            &["--default-buffer", "bag"][..],
            "--default-buffer bag ",
        ),
        (format!("[check]\n{bag}"), &[], ""),
        (format!("[check]\n{bag}\ninvariants = true"), &[], ""),
        (
            format!("[check]\n{bag}"),
            &["--invariants"],
            "--invariants ",
        ),
        (
            format!("[check]\n{bag}\ninvariants = true"),
            &["--no-invariants"],
            "--no-invariants ",
        ),
        (
            "[check]\ndefault-buffer = \"perSender\"".to_string(),
            &["--default-buffer", "bag"],
            "--default-buffer bag ",
        ),
        (
            format!("[check]\nmode = \"pex\"\n[check.ci]\n{bag}\nmode = \"bugfinding\""),
            &["--profile", "ci"],
            "--profile ci ",
        ),
        (
            format!("[check]\nseed = 7\n[check.ci]\n{bag}"),
            &["--profile", "ci", "--invariants"],
            "--profile ci --invariants ",
        ),
    ] {
        let mut host = with_settings(&settings, model);
        assert_eq!(p(&mut host, &[&["check"], args].concat()), 1, "{settings}");
        let bug = |host: &MemHost| {
            let lines = host.stdout.lines().map(str::trim);
            let lines = lines.filter(|l| ["Bug (", "Location:"].iter().any(|k| l.contains(k)));
            lines.map(str::to_string).collect::<Vec<_>>()
        };
        let first = bug(&host);
        assert!(!first.is_empty(), "{}", host.stdout);
        let line = host
            .stdout
            .lines()
            .find_map(|l| l.trim().strip_prefix("Replay:"));
        let line = line.expect(&host.stdout).trim().to_string();
        let expected = format!("{options}--strategy replay:");
        assert!(line.starts_with(&expected), "{settings} {args:?}: {line}");

        let again: Vec<&str> = std::iter::once("check").chain(line.split(' ')).collect();
        assert_eq!(p(&mut host, &again), 1, "{settings}: {line}");
        assert_eq!(bug(&host), first, "{settings}: {line}");
        let title = "[FAIL] tc (mode: bugfinding, default buffer: bag, schedules: 1, bugs: 1)";
        assert!(host.stdout.starts_with(title), "{}", host.stdout);
    }
}

// ---- All projects -------------------------------------------------------------------------------

/// Projects with one test each: it passes, fails, or checks nothing because of its `assume`.
fn repository(list: &str) -> MemHost {
    let mut host = MemHost::new();
    host.cwd = "/repo".to_string();
    host.add_file("/repo/p.toml", format!("[workspace]\nprojects = {list}"));
    for (folder, body) in [
        ("good", ""),
        ("bad", "assert false, \"no\";"),
        ("group/none", "assume false;"),
        ("group/also", "print \"hello\";"),
    ] {
        let name = folder.rsplit('/').next().unwrap();
        host.add_file(&format!("/repo/{folder}/p.toml"), toml(name));
        host.add_file(&format!("/repo/{folder}/src/M.p"), model(body));
    }
    host.add_file("/repo/group/.old/p.toml", toml("old"));
    host.add_file("/repo/group/docs/readme.md", "");
    host.add_file("/repo/group/file", "");
    host
}

fn strings(of: &[&str]) -> Vec<String> {
    of.iter().map(|s| s.to_string()).collect()
}

/// The names of the projects that `p check --all` checks, in this order.
fn checked(host: &mut MemHost, args: &[&str]) -> (i32, Vec<String>) {
    let (rc, reports) = reports(host, &[&["--all"], args].concat());
    let names = reports.into_iter().map(|r| r.project.expect("a name"));
    (rc, names.collect())
}

#[test]
fn checks_all_projects_of_a_repository() {
    for (list, projects, rc) in [
        ("[\"good\"]", &["good"][..], 0),
        ("[\"group/*\", \"good\"]", &["also", "none", "good"], 3),
        ("[\"*\"]", &["bad", "good"], 1),
        ("[\"*/*\"]", &["also", "none"], 3),
        ("[\"*/none\", \"bad/\"]", &["none", "bad"], 1),
        // Each once.
        ("[\"good\", \"*\", \"./good\"]", &["good", "bad"], 1),
    ] {
        let mut host = repository(list);
        let (found, names) = checked(&mut host, &[]);
        assert_eq!((found, &names[..]), (rc, &strings(projects)[..]), "{list}");
    }
}

#[test]
fn finds_the_list_of_projects_from_inside_of_one() {
    let mut host = repository("[\"good\", \"group/also\"]");
    let all = (0, vec!["good".to_string(), "also".to_string()]);
    for cwd in ["/repo", "/repo/bad", "/repo/group/also/src"] {
        host.cwd = cwd.to_string();
        assert_eq!(checked(&mut host, &[]), all, "{cwd}");
    }
    host.cwd = "/".to_string();
    for path in ["repo", "/repo", "repo/p.toml"] {
        assert_eq!(checked(&mut host, &[path]), all, "{path}");
    }
    // A project with a list belongs to it.
    host.add_file(
        "/repo/p.toml",
        toml("top") + "[workspace]\nprojects = [\"good\", \".\"]",
    );
    host.add_file("/repo/src/M.p", model(""));
    let names = vec!["top".to_string(), "good".to_string()];
    assert_eq!(checked(&mut host, &["/repo"]), (0, names));
    // Alone it is a project like any other.
    let (_, reports) = reports(&mut host, &["/repo"]);
    assert_eq!(reports[0].project.as_deref(), Some("top"));
}

#[test]
fn the_text_names_each_project_and_sums_up() {
    let mut host = repository("[\"good\", \"bad\", \"group/*\"]");
    host.add_file("/repo/group/also/src/M.p", "machine {");
    assert_eq!(p(&mut host, &["check", "--all", "-s", "2"]), 1);
    let shown: Vec<&str> = (host.stdout.lines())
        .filter(|line| line.is_empty() || line.starts_with("Project") || line.starts_with('['))
        .collect();
    let title = "tc (mode: bugfinding, schedules: 2, bugs: 0)";
    let (pass, none) = (
        format!("[PASS] {title}"),
        format!("[NOTHING CHECKED] {title}"),
    );
    assert_eq!(
        shown,
        [
            "Project good",
            &*pass,
            "",
            "Project bad",
            "[FAIL] tc (mode: bugfinding, schedules: 1, bugs: 1)",
            "",
            "Project also",
            "",
            "Project none",
            &*none,
            "",
            "Projects: 1 passed, 2 failed (bad, also), 1 inconclusive (none)",
        ]
    );
    let error = "/repo/group/also/src/M.p:1:";
    assert!(host.stderr.contains(error), "{}", host.stderr);

    let mut host = repository("[\"good\"]");
    assert_eq!(p(&mut host, &["check", "--all"]), 0);
    let end = "\n\nProjects: 1 passed\n";
    assert!(host.stdout.ends_with(end), "{}", host.stdout);
}

#[test]
fn the_other_views_name_the_project_too() {
    let mut host = repository("[\"good\", \"group/none\"]");
    let args = ["check", "--all", "--ndjson", "-s", "1"];
    assert_eq!(p(&mut host, &args), 3);
    let lines: Vec<serde_json::Value> = (host.stdout.lines())
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let read = |line: &serde_json::Value| format!("{} {}", line["type"], line["project"]);
    let read: Vec<String> = lines.iter().map(read).collect();
    let expected = [
        "\"progress\" \"good\"",
        "\"result\" \"good\"",
        "\"progress\" \"none\"",
        "\"result\" \"none\"",
    ];
    assert_eq!(read, expected);

    assert_eq!(p(&mut host, &["check", "--all", "--mermaid"]), 3);
    let titles: Vec<&str> = (host.stdout.lines())
        .filter(|line| line.starts_with('#') || line.starts_with("```m"))
        .collect();
    let expected = [
        "# good",
        "## tc",
        "```mermaid",
        "# none",
        "## tc",
        "```mermaid",
    ];
    assert_eq!(titles, expected);
    assert!(!host.stdout.contains("Projects:"));

    // Without a `p.toml` there is no name.
    let mut host = host_in("/w", &[("/w/M.p", &model(""))]);
    assert_eq!(p(&mut host, &["check", "--ndjson", "-s", "1", "M.p"]), 0);
    assert!(!host.stdout.contains("project"), "{}", host.stdout);
}

#[test]
fn each_project_has_its_own_settings() {
    let mut host = repository("[\"good\", \"group/also\"]");
    let settings = "[check]\nschedules = 5\n[check.ci]\nschedules = 6\n";
    host.add_file("/repo/good/p.toml", toml("good") + settings);
    let mut schedules = |args: &[&str]| -> Vec<usize> {
        let (rc, reports) = reports(&mut host, &[&["--all"], args].concat());
        assert_eq!(rc, 0);
        reports.iter().map(|r| r.schedules_explored).collect()
    };
    assert_eq!(schedules(&[]), [5, 100]);
    assert_eq!(schedules(&["-s", "2"]), [2, 2]);

    // Every project has to know the profile, or it would be checked less than somebody thinks.
    assert_eq!(p(&mut host, &["check", "--all", "--profile", "ci"]), 2);
    assert_eq!(host.stdout, "");
    let error = "error: project 'also' has no profile 'ci'; its p.toml has none\n";
    assert_eq!(host.stderr, error);
    host.add_file("/repo/group/also/p.toml", toml("also") + "[check.ci]");
    let (rc, reports) = reports(&mut host, &["--all", "--profile", "ci"]);
    let schedules: Vec<usize> = reports.iter().map(|r| r.schedules_explored).collect();
    assert_eq!((rc, schedules), (0, vec![6, 100]));
}

/// A mistake in the last `p.toml` shows up before the first project runs, and all of them do.
#[test]
fn nothing_runs_if_a_project_file_is_wrong() {
    let mut host = repository("[\"good\", \"bad\", \"group/also\"]");
    host.add_file("/repo/bad/p.toml", toml("bad") + "[check]\nseed = \"x\"");
    host.add_file(
        "/repo/group/also/p.toml",
        toml("also") + "[check]\nmode = \"x\"",
    );
    assert_eq!(p(&mut host, &["check", "--all"]), 1);
    assert_eq!(host.stdout, "");
    for place in ["/repo/bad/p.toml:4:8", "/repo/group/also/p.toml:4:8"] {
        assert!(host.stderr.contains(place), "{}", host.stderr);
    }
    let (rc, reports) = reports(&mut host, &["--all"]);
    assert_eq!((rc, reports.len()), (1, 2));
    assert!(reports.iter().all(|r| r.verdict == Verdict::NotRun));

    // The name is wrong only for the compiler of P.
    let mut reserved = repository("[\"good\", \"bad\"]");
    reserved.add_file("/repo/bad/p.toml", toml("machine"));
    assert_eq!(p(&mut reserved, &["check", "--all"]), 1);
    assert_eq!(reserved.stdout, "");
    let error = "error[P0005]: 'machine' is a word of P";
    assert!(reserved.stderr.starts_with(error), "{}", reserved.stderr);

    // A command that is wrong for one, and a file that is wrong for another.
    host.add_file(
        "/repo/group/also/p.toml",
        toml("also") + "[check.ci]\nmode = \"x\"",
    );
    let args = ["check", "--all", "--profile", "ci"];
    assert_eq!(p(&mut host, &args), 1);
    let text = "error: project 'good' has no profile 'ci'; its p.toml has none\nerror[P0005]:";
    assert!(host.stderr.contains(text), "{}", host.stderr);

    let mut host = repository("[\"good\", \"bad\"]");
    host.add_file("/repo/bad/p.toml", toml("good"));
    assert_eq!(p(&mut host, &["check", "--all"]), 1);
    let error = "error[P0005]: two projects have the name 'good': '/repo/good/p.toml' and \
                 '/repo/bad/p.toml'\n";
    assert_eq!((&*host.stdout, &*host.stderr), ("", error));
}

#[test]
fn says_what_is_wrong_with_the_list() {
    for (list, at, problem) in [
        (
            "[\"nope\"]",
            13,
            "'nope': no project there: no folder with a p.toml",
        ),
        (
            "[\"good\", \"nope/*\"]",
            21,
            "'nope/*': no project there: no folder with a p.toml",
        ),
        (
            "[\"group\"]",
            13,
            "'group': no project there: no folder with a p.toml",
        ),
        (
            "[\"/repo/good\"]",
            13,
            "'/repo/good': the folder of a project has to be below the workspace",
        ),
        (
            "[\"go*\"]",
            13,
            "'go*': '*' stands for a whole name of a folder",
        ),
        (
            "[\"**\"]",
            13,
            "'**': '*' stands for a whole name of a folder",
        ),
    ] {
        let mut host = repository(list);
        assert_eq!(p(&mut host, &["check", "--all"]), 1, "{list}");
        let text = format!("error[P0002]: {problem}\n  --> /repo/p.toml:2:{at}\n");
        assert!(host.stderr.starts_with(&text), "{}", host.stderr);
        assert_eq!(host.stdout, "");
    }
    let mut host = repository("[\"a\", \"b\"]");
    assert_eq!(p(&mut host, &["check", "--all"]), 1);
    assert_eq!(host.stderr.matches("error[P0002]").count(), 2);
    let (rc, reports) = reports(&mut host, &["--all"]);
    assert_eq!((rc, reports.len(), reports[0].lints.len()), (1, 1, 2));

    let help = "  = help: a workspace has a table `[workspace]` with `projects = [\"client\", \
                \"server\"]`\n";
    let mut host = repository("[\"good\"]");
    host.add_file("/repo/p.toml", toml("top"));
    for (args, cwd, error) in [
        (
            &[][..],
            "/repo/good",
            "no p.toml here or in a folder above lists projects",
        ),
        (&["/repo"], "/", "'/repo/p.toml' lists no projects"),
        (&["/repo/group"], "/", "no p.toml in '/repo/group'"),
    ] {
        host.cwd = cwd.to_string();
        assert_eq!(p(&mut host, &[&["check", "--all"], args].concat()), 1);
        assert_eq!(host.stderr, format!("error[P0002]: {error}\n{help}"));
    }

    // Without `--all`, a file with only a list is no project.
    let mut host = repository("[\"good\"]");
    for command in ["check", "compile"] {
        assert_eq!(p(&mut host, &[command]), 1);
        let error = "error[P0002]: '/repo/p.toml' only lists other projects\n  = help: check them \
                     all with `p check --all`, or name the folder of one of them\n";
        assert_eq!(host.stderr, error);
    }
}

/// `--mode feedbackpct` cannot test a `reachable`. Alone, such a command ends with 2.
#[test]
fn settings_that_do_not_fit_a_test_count_as_failed() {
    let mut host = repository("[\"good\", \"group/*\"]");
    let toml = toml("also") + "[check]\nmode = \"feedbackpct\"";
    host.add_file("/repo/group/also/p.toml", toml);
    let test = "main Main;";
    let model = model("");
    assert_eq!(model.matches(test).count(), 1);
    let model = model.replace(test, "main Main; reachable started: true;");
    host.add_file("/repo/group/also/src/M.p", model);
    assert_eq!(p(&mut host, &["check", "--all"]), 1);
    let error = "error: test 'tc' has an `expect violation` or a `reachable`";
    assert!(host.stderr.starts_with(error), "{}", host.stderr);
    let end = "Projects: 1 passed, 1 failed (also), 1 inconclusive (none)\n";
    assert!(host.stdout.ends_with(end), "{}", host.stdout);
}

/// A list does not stand for the projects in it, so this is an error and no silent gap.
#[test]
fn a_list_in_a_list_is_no_project() {
    let mut host = repository("[\"good\", \"group\"]");
    host.add_file("/repo/group/p.toml", "[workspace]\nprojects = [\"also\"]");
    assert_eq!(p(&mut host, &["check", "--all"]), 1);
    let error = "error[P0002]: '/repo/group/p.toml' only lists other projects\n";
    assert!(host.stderr.starts_with(error), "{}", host.stderr);
    let end = "Projects: 1 passed, 1 failed (/repo/group/p.toml)\n";
    assert!(host.stdout.ends_with(end), "{}", host.stdout);
}

#[test]
fn some_options_are_for_one_project() {
    let mut host = repository("[\"good\"]");
    for (args, option) in [
        (&["-tc", "tc"][..], "-tc"),
        (&["--list-tests"], "--list-tests"),
        (&["--mutation"], "--mutation"),
        (&["--legacy-output"], "--legacy-output"),
        (&["-o", "out"], "--outdir"),
        (&["good/src/M.p"], "a list of .p files"),
    ] {
        assert_eq!(p(&mut host, &[&["check", "--all"], args].concat()), 2);
        let text = format!("error: {option} is for one project, so it does not work with --all\n");
        assert_eq!(host.stderr, text);
        assert_eq!(host.stdout, "");
    }
}

#[test]
fn a_project_with_rust_code_is_not_run_with_the_others() {
    let mut host = repository("[\"good\", \"group/also\"]");
    host.add_file("/repo/good/foreign/F.rs", "fn main() {}");
    assert_eq!(p(&mut host, &["check", "--all"]), 1);
    let error = "error: the project has Rust code ('/repo/good/foreign/F.rs'), which --all does \
                 not run\n  = help: check this project on its own, with --allow-foreign\n";
    assert_eq!(host.stderr, error);
    let end = "Projects: 1 passed, 1 failed (good)\n";
    assert!(host.stdout.ends_with(end), "{}", host.stdout);
    let args = ["check", "--all", "--ignore-foreign-files"];
    assert_eq!(p(&mut host, &args), 0, "{}", host.stderr);
    // The model does not call the code, so nothing is missing.
    assert_eq!(p(&mut host, &["check", "good"]), 0, "{}", host.stderr);
}

// ---- A new project ------------------------------------------------------------------------------

#[test]
fn a_new_project_passes() {
    let mut host = host_in("/w", &[]);
    assert_eq!(p(&mut host, &["new", "teams/lock"]), 0);
    let text =
        "Created the project 'lock' in teams/lock/. To check it:\n\n  cd teams/lock\n  p check\n";
    assert_eq!((&*host.stdout, &*host.stderr), (text, ""));

    host.cwd = "/w/teams/lock".to_string();
    assert_eq!(p(&mut host, &["compile"]), 0);
    assert_eq!(host.stderr, "");
    assert_eq!(p(&mut host, &["fmt", "--check"]), 0, "{}", host.stderr);
    for args in [
        &[][..],
        &["--mode", "pex"],
        &["--default-buffer", "bag"],
        &["--mode", "pex", "--default-buffer", "bag"],
    ] {
        let (rc, reports) = reports(&mut host, args);
        assert_eq!((rc, reports.len()), (0, 2), "{args:?}");
        for report in &reports {
            assert_eq!(report.verdict, Verdict::Pass);
            assert_eq!(report.project.as_deref(), Some("lock"));
            assert!(report.lints.is_empty(), "{:?}", report.lints);
            assert!(report.hot_specs()[0].became_hot > 0);
        }
    }
    let (_, normal) = reports(&mut host, &[]);
    let (_, ci) = reports(&mut host, &["--profile", "ci"]);
    let runs = [normal[0].schedules_explored, ci[0].schedules_explored];
    assert_eq!(runs, [1000, 10000]);
}

/// The spec of a new project is not there only to look at.
#[test]
fn a_new_project_notices_a_wrong_server() {
    let answer = "send request.from, eAnswer, request;";
    for (instead, message) in [
        (
            "if (request.number == 1) { send request.from, eAnswer, request; }",
            "liveness",
        ),
        (
            "send request.from, eAnswer, (from = request.from, number = 7);",
            "is not open",
        ),
        (
            "send request.from, eAnswer, request; send request.from, eAnswer, request;",
            "is not open",
        ),
    ] {
        let mut host = host_in("/w", &[]);
        assert_eq!(p(&mut host, &["new", "lock"]), 0);
        let file = "/w/lock/src/Server.p";
        let server = host.files[file].clone();
        assert_eq!(server.matches(answer).count(), 1);
        host.add_file(file, server.replace(answer, instead));
        assert_eq!(p(&mut host, &["check", "lock"]), 1, "{instead}");
        let found = host.stdout.to_lowercase().contains(message);
        assert!(found, "{instead}: {}", host.stdout);
    }
}

#[test]
fn new_does_not_write_over_anything() {
    let files = [("/w/full/notes.txt", "mine"), ("/w/file", "mine")];
    let mut host = host_in("/w", &files);
    for folder in ["full", "full/", "file"] {
        let before = host.files.clone();
        assert_eq!(p(&mut host, &["new", folder]), 1);
        let name = folder.trim_end_matches('/');
        let error = format!("error: '{name}' exists already\n");
        assert_eq!((&*host.stdout, &*host.stderr), ("", &*error));
        assert_eq!(host.files, before);
    }
    let wrong_name = |name: &str| {
        format!(
            "error: '{name}' cannot be the name of a project: use letters, digits and '_', no \
             digit at the start, and no word that P reserves\n"
        )
    };
    for (args, error) in [
        (&["two-phase"][..], wrong_name("two-phase")),
        (&["a/2pc"], wrong_name("2pc")),
        (&["machine"], wrong_name("machine")),
        (&["."], wrong_name(".")),
        (&["/"], wrong_name("")),
        (
            &[],
            "error: p new needs the folder for the project, as in `p new lock`\n".to_string(),
        ),
        (
            &["a", "b"],
            "error: p new creates one project\n".to_string(),
        ),
        (&["--x"], "error: unrecognized option '--x'\n".to_string()),
    ] {
        assert_eq!(p(&mut host, &[&["new"], args].concat()), 2, "{args:?}");
        assert_eq!(host.stderr, error);
    }
    assert_eq!(p(&mut host, &["new", "--help"]), 0);
    assert!(host.stdout.starts_with("Usage: p new <folder>\n"));
    assert_eq!(host.files.len(), 2);
}

#[test]
fn new_can_use_an_empty_folder() {
    let mut host = host_in("/w", &[]);
    host.dirs.insert("/w/lock".to_string());
    assert_eq!(p(&mut host, &["new", "lock"]), 0, "{}", host.stderr);
    assert!(host.files.contains_key("/w/lock/p.toml"));
}

// ---- The formatter ------------------------------------------------------------------------------

#[test]
fn formats_the_files_of_the_project() {
    let files = [
        ("/w/p.toml", &*toml("w")),
        ("/w/src/A.p", "event   eA;\n"),
        ("/w/test/B.p", "event eB;\n"),
        ("/w/Loose.p", "event   eLoose;\n"),
        ("/w/foreign/F.cs", ""),
    ];
    let mut host = host_in("/w/src", &files);
    assert_eq!(p(&mut host, &["fmt", "--check"]), 1);
    assert_eq!(host.stderr, "Diff in /w/src/A.p\n");
    assert_eq!(p(&mut host, &["fmt"]), 0);
    assert_eq!(host.stdout, "Formatted 1 file(s)\n");
    assert_eq!(host.files["/w/src/A.p"], "event eA;\n");
    assert_eq!(host.files["/w/Loose.p"], "event   eLoose;\n");
    assert_eq!(p(&mut host, &["fmt", "--check"]), 0);

    let mut host = host_in("/", &[]);
    assert_eq!(p(&mut host, &["fmt"]), 2);
    let error = "error[P0002]: no p.toml here or in a folder above\n";
    assert!(host.stderr.starts_with(error), "{}", host.stderr);
}
