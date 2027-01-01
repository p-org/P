//! Host-abstracted console & filesystem traits so `p-driver` stays 100% pure & `wasm32`-safe.

use std::collections::{BTreeMap, BTreeSet};

use p_project::ProjectFs;

/// Abstraction over console and filesystem so all core commands run unchanged in native CLI,
/// in-memory tests, LSP, and `wasm32`.
pub trait Host {
    fn read_to_string(&self, path: &str) -> Result<String, String>;
    fn exists(&self, path: &str) -> bool;
    fn is_dir(&self, path: &str) -> bool;
    fn read_dir(&self, dir: &str) -> Result<Vec<String>, String>;
    fn canonicalize(&self, path: &str) -> Result<String, String>;
    fn write_file(&mut self, path: &str, contents: &str) -> Result<(), String>;
    /// Removes a file, and the folders above it that are empty then.
    fn remove_file(&mut self, path: &str) -> Result<(), String> {
        Err(format!("'{path}' cannot be removed here"))
    }
    fn write_stdout(&mut self, text: &str);
    fn write_stderr(&mut self, text: &str);
}

/// Zero-copy adapter exposing `&dyn Host` as `p_project::ProjectFs`.
pub struct HostProjectFs<'a>(pub &'a dyn Host);

impl ProjectFs for HostProjectFs<'_> {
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
}

/// Pure in-memory [`Host`] implementation for deterministic unit and CLI tests.
#[derive(Debug, Default)]
pub struct MemHost {
    pub files: BTreeMap<String, String>,
    pub dirs: BTreeSet<String>,
    /// The current folder. Empty: relative paths stay as they are.
    pub cwd: String,
    pub stdout: String,
    pub stderr: String,
}

impl MemHost {
    pub fn new() -> Self {
        Self::default()
    }

    /// The path from the current folder.
    fn normalize_path(&self, path: &str) -> String {
        match self.cwd.is_empty() || path.starts_with('/') {
            true => normalize_path(path),
            false => normalize_path(&format!("{}/{path}", self.cwd)),
        }
    }

    pub fn add_file(&mut self, path: &str, content: impl Into<String>) {
        let norm = self.normalize_path(path);
        let mut cur = parent_of(&norm);
        while let Some(d) = cur {
            if d.is_empty() {
                break;
            }
            self.dirs.insert(d.to_string());
            if d == "/" {
                break;
            }
            cur = parent_of(d);
        }
        self.files.insert(norm, content.into());
    }
}

impl Host for MemHost {
    fn read_to_string(&self, path: &str) -> Result<String, String> {
        let norm = self.normalize_path(path);
        self.files
            .get(&norm)
            .cloned()
            .ok_or_else(|| format!("file not found: {norm}"))
    }

    fn exists(&self, path: &str) -> bool {
        let norm = self.normalize_path(path);
        self.files.contains_key(&norm) || self.dirs.contains(&norm)
    }

    fn is_dir(&self, path: &str) -> bool {
        let norm = self.normalize_path(path);
        self.dirs.contains(&norm)
    }

    fn read_dir(&self, dir: &str) -> Result<Vec<String>, String> {
        let norm = self.normalize_path(dir);
        if !self.dirs.contains(&norm) {
            return Err(format!("not a directory: {norm}"));
        }
        let prefix = if norm == "/" {
            "/".to_string()
        } else {
            format!("{norm}/")
        };
        let mut out = BTreeSet::new();
        for p in self.files.keys().chain(self.dirs.iter()) {
            if let Some(rest) = p.strip_prefix(&prefix)
                && !rest.is_empty()
            {
                let child = rest.split('/').next().unwrap();
                out.insert(format!("{prefix}{child}"));
            }
        }
        Ok(out.into_iter().collect())
    }

    fn canonicalize(&self, path: &str) -> Result<String, String> {
        Ok(self.normalize_path(path))
    }

    fn write_file(&mut self, path: &str, contents: &str) -> Result<(), String> {
        self.add_file(path, contents);
        Ok(())
    }

    fn remove_file(&mut self, path: &str) -> Result<(), String> {
        let norm = self.normalize_path(path);
        if self.files.remove(&norm).is_none() {
            return Err(format!("file not found: {norm}"));
        }
        let mut folder = parent_of(&norm);
        while let Some(dir) = folder.filter(|dir| self.read_dir(dir).is_ok_and(|d| d.is_empty())) {
            self.dirs.remove(dir);
            folder = parent_of(dir);
        }
        Ok(())
    }

    fn write_stdout(&mut self, text: &str) {
        self.stdout.push_str(text);
    }

    fn write_stderr(&mut self, text: &str) {
        self.stderr.push_str(text);
    }
}

fn normalize_path(path: &str) -> String {
    let p = path.replace('\\', "/");
    let abs = p.starts_with('/');
    let mut stack: Vec<&str> = Vec::new();
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if let Some(last) = stack.last()
                    && *last != ".."
                {
                    stack.pop();
                    continue;
                }
                if !abs {
                    stack.push("..");
                }
            }
            s => stack.push(s),
        }
    }
    let joined = stack.join("/");
    if abs {
        format!("/{joined}")
    } else if joined.is_empty() {
        ".".to_string()
    } else {
        joined
    }
}

fn parent_of(path: &str) -> Option<&str> {
    let trimmed = path.trim_end_matches('/');
    trimmed.rsplit_once('/').map(|(p, _)| {
        if p.is_empty() && trimmed.starts_with('/') {
            "/"
        } else {
            p
        }
    })
}
