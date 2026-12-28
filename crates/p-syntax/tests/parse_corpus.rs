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
