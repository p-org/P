//! Parse corpus test across every `.p` file in `Tst/RegressionTests/` and `Tutorial/`.

use std::path::{Path, PathBuf};

use p_span::SourceMap;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn collect_p_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let p = entry.path();
        if entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.starts_with('.'))
        {
            continue;
        }
        if p.is_dir() {
            collect_p_files(&p, out);
        } else if p.extension().and_then(|e| e.to_str()) == Some("p") {
            out.push(p);
        }
    }
}

#[test]
fn parses_all_tutorials_without_errors() {
    let root = repo_root();
    let mut files = Vec::new();
    collect_p_files(&root.join("Tutorial"), &mut files);
    assert!(
        files.len() >= 60,
        "expected >= 60 tutorial .p files, found {}",
        files.len()
    );

    let mut failures = Vec::new();
    for path in &files {
        let rel = path.strip_prefix(&root).unwrap().display().to_string();
        let bytes = std::fs::read(path).expect("read tutorial .p");
        let src = String::from_utf8_lossy(&bytes);
        let mut sm = SourceMap::new();
        let fid = sm.add_file(&rel, src.as_ref());
        let out = p_syntax::parse(fid, src.as_ref());
        if !out.errors.is_empty() {
            let rendered: Vec<String> = out.errors.iter().map(|d| d.render_short(&sm)).collect();
            failures.push(format!("{rel}:\n  {}", rendered.join("\n  ")));
        }
    }
    assert!(
        failures.is_empty(),
        "tutorial parse failures ({} of {} files):\n{}",
        failures.len(),
        files.len(),
        failures.join("\n")
    );
}

#[test]
fn parses_all_non_static_error_regression_tests_without_errors() {
    let root = repo_root();
    let mut files = Vec::new();
    collect_p_files(&root.join("Tst/RegressionTests"), &mut files);
    assert!(
        files.len() >= 400,
        "expected >= 400 regression .p files, found {}",
        files.len()
    );

    let mut failures = Vec::new();
    let mut checked_clean = 0usize;
    let mut checked_static_err = 0usize;

    for path in &files {
        let rel = path.strip_prefix(&root).unwrap().display().to_string();
        let src = std::fs::read_to_string(path).expect("read regression .p");
        let mut sm = SourceMap::new();
        let fid = sm.add_file(&rel, &src);
        let out = p_syntax::parse(fid, &src);

        if rel.contains("/StaticError/") {
            // StaticError tests may intentionally contain syntax errors — verify zero panics
            // and that every emitted error has a valid span.
            checked_static_err += 1;
            for err in &out.errors {
                assert!(
                    err.primary_span().is_some(),
                    "diagnostic in {rel} missing span: {}",
                    err.message
                );
            }
        } else {
            checked_clean += 1;
            if !out.errors.is_empty() {
                let rendered: Vec<String> =
                    out.errors.iter().map(|d| d.render_short(&sm)).collect();
                failures.push(format!("{rel}:\n  {}", rendered.join("\n  ")));
            }
        }
    }

    assert!(checked_clean > 200);
    assert!(checked_static_err > 100);
    assert!(
        failures.is_empty(),
        "non-StaticError regression parse failures ({} of {} files):\n{}",
        failures.len(),
        checked_clean,
        failures.join("\n")
    );
}

#[test]
fn parses_all_p4_gap_closing_fixtures_without_errors() {
    let root = repo_root();
    let mut files = Vec::new();
    collect_p_files(&root.join("Tst/P4Tests"), &mut files);
    assert!(
        files.len() >= 14,
        "expected >= 14 P4Tests .p fixtures, found {}",
        files.len()
    );

    let mut failures = Vec::new();
    for path in &files {
        let rel = path.strip_prefix(&root).unwrap().display().to_string();
        let src = std::fs::read_to_string(path).expect("read P4Tests .p");
        let mut sm = SourceMap::new();
        let fid = sm.add_file(&rel, &src);
        let out = p_syntax::parse(fid, &src);
        if !out.errors.is_empty() {
            let rendered: Vec<String> = out.errors.iter().map(|d| d.render_short(&sm)).collect();
            failures.push(format!("{rel}:\n  {}", rendered.join("\n  ")));
        }
    }
    assert!(
        failures.is_empty(),
        "P4Tests parse failures ({} of {} files):\n{}",
        failures.len(),
        files.len(),
        failures.join("\n")
    );
}

/// Every `.p` file of the repository that has no syntax errors.
fn correct_programs() -> Vec<(String, String)> {
    let root = repo_root();
    let mut files = Vec::new();
    collect_p_files(&root.join("Tutorial"), &mut files);
    collect_p_files(&root.join("Tst"), &mut files);
    let programs: Vec<(String, String)> = (files.iter())
        .map(|path| {
            let name = path.strip_prefix(&root).unwrap().display().to_string();
            let bytes = std::fs::read(path).expect("read .p");
            (name, String::from_utf8_lossy(&bytes).into_owned())
        })
        .filter(|(name, src)| errors(name, src).is_empty())
        .collect();
    assert!(programs.len() >= 700, "found {}", programs.len());
    programs
}

/// The code and the line of each syntax error.
fn errors(name: &str, src: &str) -> Vec<(&'static str, usize)> {
    let mut sm = SourceMap::new();
    let fid = sm.add_file(name, src);
    let line = |offset: u32| src[..offset as usize].matches('\n').count() + 1;
    (p_syntax::parse(fid, src).errors.iter())
        .map(|d| (d.code.unwrap(), line(d.primary_span().unwrap().start)))
        .collect()
}

/// Without a `;` at the end of a line, there is one error, on this line, and none after it.
#[test]
fn a_missing_semicolon_is_reported_once_and_on_its_line() {
    use p_syntax::TokenKind::{Eof, Ident, RBrace, Semi};
    let (mut tried, mut wrong) = (0, Vec::new());
    for (name, src) in correct_programs() {
        // It has a variable `before`, and `x = y` with `before = 1;` below it reads `y before ..`.
        if name.ends_with("specification_names.p") {
            continue;
        }
        let mut sm = SourceMap::new();
        let tokens = p_syntax::lex(sm.add_file(&name, &src), &src).tokens;
        for pair in tokens.windows(2) {
            let (semi, next) = (pair[0].span, pair[1]);
            let is_last = src[semi.end as usize..next.span.start as usize].contains('\n');
            let starts_line = next.kind.is_keyword() || matches!(next.kind, Ident | RBrace | Eof);
            if pair[0].kind != Semi || !is_last || !starts_line {
                continue;
            }
            let broken = format!(
                "{} {}",
                &src[..semi.start as usize],
                &src[semi.end as usize..]
            );
            let line = src[..semi.start as usize].matches('\n').count() + 1;
            let found = errors(&name, &broken);
            // `machine M { };` is also right without it. The conditions of a `while` that only
            // proofs use are ordinary names, so the parser takes a wrong one for a statement.
            let text = src.lines().nth(line - 1).unwrap().trim_start();
            if !found.is_empty()
                && !text.starts_with("done_with")
                && !text.starts_with("decreasing")
            {
                tried += 1;
                if found != [("E0011", line)] {
                    wrong.push(format!("{name}:{line}: {found:?}"));
                }
            }
        }
    }
    assert!(tried > 20_000, "tried {tried}");
    assert!(
        wrong.is_empty(),
        "{} of {tried} wrong:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(40)].join("\n")
    );
}

/// The hints look at the tokens around an error, wherever it is. They may be useless there, but they
/// must not crash, and the parser has to come to an end.
#[test]
fn a_broken_program_gives_errors_and_no_crash() {
    let mut random = 0x2545_F491_4F6C_DD1D_u64;
    let mut below = |n: usize| {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        (random % n as u64) as usize
    };
    let foreign = [
        "++", "=>", "?", "{", "}", "(", ")", "for (", "elif", "=", ":", "not", "int", "",
    ];
    for (name, src) in correct_programs() {
        let mut sm = SourceMap::new();
        let tokens = p_syntax::lex(sm.add_file(&name, &src), &src).tokens;
        for _ in 0..12 {
            let here = tokens[below(tokens.len())].span;
            let other = tokens[below(tokens.len())].span;
            let word = match below(3) {
                0 => &src[other.start as usize..other.end as usize],
                _ => foreign[below(foreign.len())],
            };
            // Instead of this token, or before it.
            let end = [here.start, here.end][below(2)] as usize;
            let broken = format!("{} {word} {}", &src[..here.start as usize], &src[end..]);
            errors(&name, &broken);
        }
    }
}
