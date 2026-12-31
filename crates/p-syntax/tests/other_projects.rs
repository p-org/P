//! Names of other projects, such as `common.Timer`, for the parser and the formatter.

use p_span::FileId;
use p_syntax::ast::TopDecl;
use p_syntax::{
    FormatOptions, ParseOutput, format_p, format_p_with_projects, parse, parse_with_projects,
};

const OTHERS: &[&str] = &["common", "util"];

fn parsed(src: &str) -> ParseOutput {
    parse_with_projects(FileId(0), src, OTHERS)
}

fn formatted(src: &str) -> String {
    let once = format_p_with_projects(src, &FormatOptions::default(), OTHERS).expect("valid P");
    let twice = format_p_with_projects(&once, &FormatOptions::default(), OTHERS);
    assert_eq!(twice.as_deref(), Ok(&*once));
    once
}

/// The first line in the body of a function, formatted.
fn statement(src: &str, others: &[&str]) -> String {
    let src = format!("fun F() {{ {src} }}");
    let text = format_p_with_projects(&src, &FormatOptions::default(), others).expect("valid P");
    text.lines().nth(1).unwrap().trim().to_string()
}

/// Spans have the names, also if there is something between their parts.
#[test]
fn a_joined_name_is_one_name() {
    let src = "event eA: common /* x */ . Row;\nimport util.{ A, B, };\n";
    let out = parsed(src);
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    let [TopDecl::Event(event), TopDecl::Import(import)] = &out.file.decls[..] else {
        panic!("{:?}", out.file.decls);
    };
    let ty = format!("{:?}", event.payload);
    assert!(ty.contains("\"common.Row\""), "{ty}");
    assert_eq!(import.project.as_str(), "util");
    let names: Vec<_> = import.names.iter().map(|n| n.as_str()).collect();
    assert_eq!(names, ["A", "B"]);
    let span = TopDecl::Import(import.clone()).span();
    assert_eq!(
        &src[span.start as usize..span.end as usize],
        "import util.{ A, B, };"
    );
}

#[test]
fn only_names_of_projects_are_joined() {
    // `as` and `is` bind weaker than a field.
    for (src, others, expected) in [
        ("x = y as common.Row;", OTHERS, "x = y as common.Row;"),
        ("x = y as common.Row;", &[], "x = (y as common).Row;"),
        ("x = y as other.Row;", OTHERS, "x = (y as other).Row;"),
        (
            "x = (y as common.Row).a;",
            OTHERS,
            "x = (y as common.Row).a;",
        ),
        ("x = y as common.Row.a;", OTHERS, "x = (y as common.Row).a;"),
        // After a dot, the name of a project is a field.
        (
            "x = y as Row.common.Row;",
            OTHERS,
            "x = (y as Row).common.Row;",
        ),
        ("x = row.common.a;", OTHERS, "x = row.common.a;"),
        (
            "x = common.row.common.a;",
            OTHERS,
            "x = common.row.common.a;",
        ),
        ("x = common.Mode.FAST;", OTHERS, "x = common.Mode.FAST;"),
        (
            "x = (common = 1, a = common.A);",
            OTHERS,
            "x = (common = 1, a = common.A);",
        ),
    ] {
        assert_eq!(statement(src, others), expected, "{src} with {others:?}");
    }
}

#[test]
fn formats_names_of_other_projects_everywhere() {
    let src = "\
import /* a */ common . { /* b */ Timer , eStart /* c */ } ; // d
machine M { var t : common . Timer;
start state S { on common.eStart, eTimeout do H; defer common.a, common.b;
entry { common.F(3); t = new common.Timer(a = 1); if (t is common.Timer) { }
send t, common.eGo, common.LIMIT; receive { case common.eGo: (n: common.T) { } } } } }
spec S observes common.a, b { start state T { } }
module A = compose { common.Timer, B }, common.C;
invariant i: forall (t: common.Timer) :: t is common.Timer.Waiting;
test t { system replace common.A with M in common.C; main M; check common.S, common.T(3);
define common.f(n) = n; expect violation common.S; }
";
    let expected = "\
import /* a */ common.{/* b */ Timer, eStart /* c */}; // d

machine M {
    var t: common.Timer;

    start state S {
        on common.eStart, eTimeout do H;
        defer common.a, common.b;
        entry {
            common.F(3);
            t = new common.Timer(a = 1);
            if (t is common.Timer) {}
            send t, common.eGo, common.LIMIT;
            receive {
                case common.eGo: (n: common.T) {}
            }
        }
    }
}

spec S observes common.a, b {
    start state T {}
}

module A = compose { common.Timer, B }, common.C;
invariant i: forall (t: common.Timer) :: t is common.Timer.Waiting;

test t {
    system replace common.A with M in common.C;
    main M;
    check common.S, common.T(3);
    define common.f(n) = n;
    expect violation common.S;
}
";
    assert_eq!(formatted(src), expected);
}

fn first_error(out: ParseOutput) -> (String, Option<String>) {
    let error = out.errors.into_iter().next().expect("an error");
    (error.message, error.help)
}

#[test]
fn nothing_new_can_have_the_name_of_another_project() {
    for src in [
        "event common;",
        "event util.eA;",
        "type common = int;",
        "enum E { A, common }",
        "machine common { start state S { } }",
        "spec common observes e { start state S { } }",
        "module common = { M };",
        "test common { system { M }; main M; }",
        "pure common(n: int): int = n;",
        "const common = 3;",
        "fun F() { var common: int; }",
        "fun F() { for (common in 0 ..< 3) { } }",
        "invariant i: forall (common: M) :: true;",
    ] {
        let (message, help) = first_error(parsed(src));
        let end = "is another project, so nothing else can have this name";
        assert!(message.ends_with(end), "{src}: {message}");
        assert_eq!(
            help.as_deref(),
            Some("it is in the [dependencies] of the p.toml"),
            "{src}"
        );
        // Without the other project, it is a name like any other.
        if !src.contains('.') || src.contains("..<") {
            assert!(parse(FileId(0), src).errors.is_empty(), "{src}");
        }
    }
}

#[test]
fn an_import_needs_names_in_braces() {
    let no_imports = "all files of a project see each other; another project has to be in the \
                      [dependencies] of the p.toml";
    for (src, message, help) in [
        (
            "import common;",
            "expected '.{' after 'import common'",
            "write `import common.{Name};`, or write `common.Name` where you need it",
        ),
        (
            "import common.Timer;",
            "expected '.{' after 'import common'",
            "write `import common.{Timer};`, or write `common.Timer` where you need it",
        ),
        (
            "import other;",
            "expected '.{' after 'import other'",
            no_imports,
        ),
    ] {
        let expected = (message.to_string(), Some(help.to_string()));
        assert_eq!(first_error(parsed(src)), expected, "{src}");
    }
    assert_ne!(parsed("import common.{Timer}").errors, []);
    assert_ne!(parsed("import common.{common.Timer};").errors, []);
    // Which projects there are is not a question for the parser.
    assert!(parsed("import other.{Timer};").errors.is_empty());
    assert!(parsed("import common.{};").errors.is_empty());
    // `import` is no reserved word.
    let word = "fun F() { var import: int; import = 3; }\n";
    assert!(parsed(word).errors.is_empty());
    assert!(format_p(word, &FormatOptions::default()).is_ok());
}
