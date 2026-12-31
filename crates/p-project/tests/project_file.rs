//! What a `p.toml` may say, and what is reported for one that says something else.

use p_diag::{Diagnostic, codes};
use p_project::{ProjectFile, Setting, Text, is_project_name, setting_names};
use p_span::SourceMap;

fn parse(text: &str) -> Result<ProjectFile, Vec<Diagnostic>> {
    let mut source_map = SourceMap::new();
    ProjectFile::parse(source_map.add_file("p.toml", text), text)
}

fn args<'a>(settings: impl IntoIterator<Item = &'a Setting>) -> Vec<&'a str> {
    let args = settings.into_iter().flat_map(|setting| &setting.args);
    args.map(String::as_str).collect()
}

/// Each mistake as the text that it points to, its message and its help.
fn mistakes(text: &str) -> Vec<(String, String, String)> {
    let errors = parse(text).expect_err(text);
    let read = |error: Diagnostic| {
        assert_eq!(error.code, Some(codes::P_INVALID_TOML), "{text}");
        let span = error.primary_span().expect(text);
        let at = text[span.start as usize..span.end as usize].to_string();
        (at, error.message, error.help.unwrap_or_default())
    };
    errors.into_iter().map(read).collect()
}

/// The only mistake in `text`.
#[track_caller]
fn assert_mistake(text: &str, at: &str, message: &str, help: &str) {
    let expected = (at.to_string(), message.to_string(), help.to_string());
    assert_eq!(mistakes(text), [expected], "{text}");
}

#[test]
fn reads_a_project() {
    let text = "
[project]
name = \"two_phase_commit\"
[check]
schedules = 1000
max-steps = 5000
invariants = true
liveness = false
[check.ci]
schedules = 100_000
max-steps = [10, 20]
[check.deep]
mode = \"pex\"
timeout = 2.5
";
    let file = parse(text).unwrap();
    let name = file.name.unwrap();
    assert_eq!(name.text, "two_phase_commit");
    let at = &text[name.span.start as usize..name.span.end as usize];
    assert_eq!(at, "\"two_phase_commit\"");
    assert!(file.workspace.is_none());

    let defaults = [
        "--invariants",
        "--no-liveness",
        "--max-steps",
        "5000",
        "--schedules",
        "1000",
    ];
    let check = file.check;
    assert_eq!(args(&check.defaults), defaults);
    assert_eq!(args(check.with_profile(None).unwrap()), defaults);
    // Those of the profile come last, so they win.
    let ci = [
        &defaults[..],
        &["--max-steps", "10,20", "--schedules", "100000"],
    ]
    .concat();
    assert_eq!(args(check.with_profile(Some("ci")).unwrap()), ci);
    let deep = [&defaults[..], &["--mode", "pex", "--timeout", "2.5"]].concat();
    assert_eq!(args(check.with_profile(Some("deep")).unwrap()), deep);
    assert!(check.with_profile(Some("CI")).is_none());
}

#[test]
fn reads_a_workspace() {
    let file = parse("[workspace]\nprojects = [\"common\", \"tutorial/*\"]").unwrap();
    assert!(file.name.is_none());
    let folders: Vec<String> = file
        .workspace
        .unwrap()
        .into_iter()
        .map(|f| f.text)
        .collect();
    assert_eq!(folders, ["common", "tutorial/*"]);

    let both = parse("[project]\nname = \"a\"\n[workspace]\nprojects = [\"b\"]").unwrap();
    assert_eq!(both.name.unwrap().text, "a");
    assert_eq!(both.workspace.unwrap().len(), 1);
}

#[test]
fn a_profile_can_be_empty() {
    let file = parse("[project]\nname = \"a\"\n[check.ci]").unwrap();
    let settings = file.check.with_profile(Some("ci")).unwrap();
    assert!(settings.is_empty());
}

#[test]
fn every_setting_has_one_kind_of_value() {
    for name in setting_names() {
        let fitting: Vec<&str> = (["true", "7", "\"text\"", "[1, 2]", "0.5"].into_iter())
            .filter(|value| {
                let text = format!("[project]\nname = \"a\"\n[check]\n{name} = {value}");
                match parse(&text) {
                    Ok(_) => true,
                    Err(errors) => {
                        assert_eq!(errors.len(), 1, "{text}");
                        let message = &errors[0].message;
                        let expected = format!("'{name}' has to be ");
                        assert!(message.starts_with(&expected), "{message}");
                        false
                    }
                }
            })
            .collect();
        let expected: &[&str] = match name {
            "max-steps" => &["7", "[1, 2]"],
            "timeout" => &["7", "0.5"],
            "default-buffer" | "mode" | "strategy" => &["\"text\""],
            _ if fitting == ["true"] => &["true"],
            _ => &["7"],
        };
        assert_eq!(fitting, expected, "{name}");
    }
    let mut names: Vec<&str> = setting_names().collect();
    assert_eq!(names.len(), 20);
    names.dedup();
    assert!(names.is_sorted() && names.len() == 20);
}

const EXAMPLE: &str = "write, for example, `[project]` and below it `name = \"two_phase_commit\"`";

#[test]
fn says_what_is_wrong_with_the_name() {
    let name_help = "use letters, digits and '_', with no digit at the start: other projects write \
                     `name.Machine`";
    for name in ["two-phase", "2pc", "a.b", "", "größe", "a b"] {
        let text = format!("[project]\nname = \"{name}\"");
        let message = format!("'{name}' cannot be the name of a project");
        assert_mistake(&text, &format!("\"{name}\""), &message, name_help);
        assert!(!is_project_name(name));
    }
    for name in ["a", "_", "A9_b", "two_phase"] {
        assert!(is_project_name(name));
        assert!(parse(&format!("[project]\nname = \"{name}\"")).is_ok());
    }
    assert_mistake("[project]", "project", "a project needs a name", EXAMPLE);
    let taken = "'std' is the library that comes with p, so no project can have this name";
    assert_mistake("[project]\nname = \"std\"", "\"std\"", taken, "");
    assert_mistake(
        "[project]\nname = 5",
        "5",
        "'name' has to be a text in quotes",
        "",
    );
    assert_mistake(
        "project = 5",
        "5",
        "'project' has to be a table: `[project]`",
        "",
    );
}

#[test]
fn says_what_is_wrong_with_the_tables() {
    assert_mistake("", "", "an empty p.toml describes nothing", EXAMPLE);
    assert_mistake(
        "[check]\nseed = 1",
        "check",
        "[check] needs a [project]",
        "it is about one project; a workspace only lists projects",
    );
    let project = "[project]\nname = \"a\"\n";
    assert_mistake(
        &format!("{project}[chekc]"),
        "chekc",
        "unknown table 'chekc'",
        "did you mean 'check'?",
    );
    assert_mistake(
        &format!("{project}[features]"),
        "features",
        "unknown table 'features'",
        "known here: project, dependencies, check, workspace",
    );
    assert_mistake(
        &format!("{project}version = 1"),
        "version",
        "unknown key 'version'",
        "known here: name",
    );
    assert_mistake(
        &format!("check = true\n{project}"),
        "true",
        "'check' has to be a table: `[check]`",
        "",
    );

    let list_help = "write, for example, `projects = [\"client\", \"tutorial/*\"]`";
    let no_list = "a workspace needs a list of projects";
    for text in ["[workspace]", "[workspace]\nprojects = []"] {
        assert_mistake(text, "workspace", no_list, list_help);
    }
    assert_mistake(
        "[workspace]\nprojects = \"a\"",
        "\"a\"",
        "'projects' has to be a list of folders",
        "",
    );
    assert_mistake(
        "[workspace]\nprojects = [\"a\", 5]",
        "5",
        "'projects' has to be a text in quotes",
        "",
    );
    assert_mistake(
        "[workspace]\nprojects = [\"a\"]\nmembers = [\"b\"]",
        "members",
        "unknown key 'members'",
        "known here: projects",
    );
}

#[test]
fn reads_the_other_projects() {
    let project = "[project]\nname = \"a\"\n[dependencies]\n";
    assert_eq!(parse(project).unwrap().dependencies, []);
    let two = format!("{project}b = {{ path = \"../b\" }}\n[dependencies.c]\npath = \"c\"");
    let read = parse(&two).unwrap().dependencies;
    let texts: Vec<_> = (read.iter().map(|d| [&d.name, &d.path]))
        .map(|both| both.map(|text| text.text.as_str()))
        .collect();
    assert_eq!(texts, [["b", "../b"], ["c", "c"]]);
    // Both have their place in the file.
    let place = |text: &Text| &two[text.span.start as usize..text.span.end as usize];
    assert_eq!(
        [place(&read[0].name), place(&read[0].path)],
        ["b", "\"../b\""]
    );

    let help = "write `b = { path = \"../b\" }`";
    for (line, at, message, help) in [
        ("b = {}", "{}", "the project 'b' needs a path", help),
        (
            "b = \"../b\"",
            "\"../b\"",
            "the project 'b' needs a path",
            help,
        ),
        (
            "b = { path = 5 }",
            "5",
            "'path' has to be a text in quotes",
            "",
        ),
        (
            // Whatever it says: this is the only thing to correct.
            "std = \"../std\"",
            "std",
            "'std' comes with p, and every project can use it",
            "leave out this line",
        ),
        (
            "b = { version = \"1\" }",
            "version",
            "unknown key 'version'",
            "known here: path",
        ),
    ] {
        assert_mistake(&format!("{project}{line}"), at, message, help);
    }
    assert_mistake(
        "dependencies = 1\n[project]\nname = \"a\"",
        "1",
        "'dependencies' has to be a table: `[dependencies]`",
        "",
    );
    assert_mistake(
        "[workspace]\nprojects = [\"a\"]\n[dependencies]\nb = { path = \"b\" }",
        "dependencies",
        "[dependencies] needs a [project]",
        "it is about one project; a workspace only lists projects",
    );
}

#[test]
fn says_what_is_wrong_with_the_settings() {
    let with = |setting: &str| format!("[project]\nname = \"a\"\n[check]\n{setting}");
    let known: Vec<&str> = setting_names().collect();
    let known = format!("known here: {}", known.join(", "));
    for (setting, at, message, help) in [
        (
            "schedule = 5",
            "schedule",
            "unknown setting 'schedule'",
            "did you mean 'schedules'?",
        ),
        ("xyzzy = 5", "xyzzy", "unknown setting 'xyzzy'", &known),
        (
            "invariants = \"yes\"",
            "\"yes\"",
            "'invariants' has to be true or false",
            "",
        ),
        (
            "schedules = -1",
            "-1",
            "'schedules' has to be a whole number that is not negative",
            "",
        ),
        (
            "seed = 0x10",
            "0x10",
            "'seed' has to be a whole number that is not negative",
            "",
        ),
        (
            "timeout = \"1m\"",
            "\"1m\"",
            "'timeout' has to be a number of seconds",
            "",
        ),
        ("mode = pex", "pex", "", ""),
        ("mode = 5", "5", "'mode' has to be a text in quotes", ""),
        (
            "max-steps = [1]",
            "[1]",
            "'max-steps' has to be a number, or two: `[10000, 100000]`",
            "",
        ),
        (
            "max-steps = [1, true]",
            "[1, true]",
            "'max-steps' has to be a number, or two: `[10000, 100000]`",
            "",
        ),
        (
            "[check.ci]\nspeed = 1",
            "speed",
            "unknown setting 'speed'",
            "did you mean 'seed'?",
        ),
        // It is no profile with this name.
        (
            "[check.seed]\nmode = \"pex\"",
            "[check.seed]",
            "'seed' has to be a whole number that is not negative",
            "",
        ),
    ] {
        let found = mistakes(&with(setting));
        assert_eq!(found.len(), 1, "{setting}: {found:?}");
        assert_eq!(found[0].0, at, "{setting}");
        if !message.is_empty() {
            let (_, said, helped) = &found[0];
            assert_eq!((said.as_str(), helped.as_str()), (message, help));
        }
    }
}

#[test]
fn reports_all_mistakes_in_the_order_of_the_file() {
    let text = "[workspace]\nmembers = 1\n[project]\nname = 5\n[check]\nmode = 1\n[check.a]\nseed = -1\ndpor = 1";
    let found = mistakes(text);
    let at: Vec<&str> = found.iter().map(|(at, ..)| at.as_str()).collect();
    assert_eq!(at, ["members", "5", "1", "-1", "1"]);
}

/// The parser of TOML stops at its first error. The place has to be inside of the text, also for
/// one at its end.
#[test]
fn shows_where_the_file_is_no_toml() {
    for (text, line, col) in [
        ("[project", 1, 9),
        ("[project]\nname = \"a", 2, 10),
        ("[project]\nname \"a\"", 2, 6),
        ("[project]\nname = \"a\"\nname = \"b\"", 3, 1),
        ("[project]\nname = \"größe", 2, 14),
    ] {
        let mut source_map = SourceMap::new();
        let errors = ProjectFile::parse(source_map.add_file("p.toml", text), text).unwrap_err();
        assert_eq!(errors.len(), 1, "{text}: {errors:?}");
        let shown = errors[0].render_pretty(&source_map);
        let place = format!("--> p.toml:{line}:{col}\n");
        assert!(shown.contains(&place), "{shown}");
    }
}

/// `PROJECTS.md` is what people copy from.
#[test]
fn the_guide_shows_valid_files_and_all_settings() {
    let guide = include_str!("../../../Docs/p4-rust/PROJECTS.md");
    let examples: Vec<&str> = (guide.split("```toml\n").skip(1))
        .map(|rest| rest.split("```").next().unwrap())
        .collect();
    let examples: [&str; 3] = examples.try_into().unwrap();
    let project = parse(examples[0]).unwrap();
    assert_eq!(project.name.as_ref().unwrap().text, "lock");
    let settings = args(project.check.with_profile(Some("ci")).unwrap());
    let base = ["--invariants", "--schedules", "1000"];
    let profile = ["--max-steps", "5000,50000", "--schedules", "100000"];
    assert_eq!(settings, [&base[..], &profile].concat());
    let others = parse(examples[1]).unwrap().dependencies;
    let others: Vec<_> = (others.iter())
        .map(|other| (&*other.name.text, &*other.path.text))
        .collect();
    assert_eq!(others, [("common", "../common")]);
    let workspace = parse(examples[2]).unwrap().workspace.unwrap();
    let folders: Vec<&str> = workspace.iter().map(|text| text.text.as_str()).collect();
    assert_eq!(folders, ["common", "tutorial/*"]);

    let names: Vec<String> = setting_names().map(|name| format!("`{name}`")).collect();
    let list = format!("These options can be settings: {}.\n", names.join(", "));
    assert!(guide.contains(&list), "{list}");
}
