//! All P programs of the repository.

use std::fs;
use std::path::{Path, PathBuf};

fn files(dir: &Path, extension: &str, found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| Some(e.ok()?.path())).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            files(&path, extension, found);
        } else if path.extension().is_some_and(|e| e == extension) {
            found.push(path);
        }
    }
}

/// Every `.p` file, and for every project all files of its folder together.
pub fn programs() -> Vec<(PathBuf, String)> {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let (mut single, mut projects) = (Vec::new(), Vec::new());
    for dir in ["Tst", "Tutorial"] {
        files(&repo.join(dir), "p", &mut single);
        files(&repo.join(dir), "pproj", &mut projects);
    }
    let read = |path: &Path| String::from_utf8_lossy(&fs::read(path).unwrap()).into_owned();
    let mut all: Vec<(PathBuf, String)> = Vec::new();
    for project in projects {
        let mut parts = Vec::new();
        files(project.parent().unwrap(), "p", &mut parts);
        let texts: Vec<String> = parts.iter().map(|p| read(p)).collect();
        all.push((project, texts.join("\n")));
    }
    all.extend(single.into_iter().map(|path| {
        let text = read(&path);
        (path, text)
    }));
    all
}
