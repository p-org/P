#![forbid(unsafe_code)]
//! Thin CLI entrypoint and OS [`Host`] adapter for P 4.0 (`p`).

use std::io::Write;
use std::path::Path;

use p_driver::Host;

struct NativeHost;

impl Host for NativeHost {
    fn read_to_string(&self, path: &str) -> Result<String, String> {
        std::fs::read_to_string(path).map_err(|e| e.to_string())
    }

    fn exists(&self, path: &str) -> bool {
        Path::new(path).exists()
    }

    fn is_dir(&self, path: &str) -> bool {
        Path::new(path).is_dir()
    }

    fn read_dir(&self, dir: &str) -> Result<Vec<String>, String> {
        let mut entries = Vec::new();
        for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            entries.push(entry.path().to_string_lossy().into_owned());
        }
        entries.sort();
        Ok(entries)
    }

    fn canonicalize(&self, path: &str) -> Result<String, String> {
        std::fs::canonicalize(path)
            .map(|p| p.to_string_lossy().into_owned())
            .map_err(|e| e.to_string())
    }

    fn write_stdout(&mut self, text: &str) {
        let _ = std::io::stdout().write_all(text.as_bytes());
    }

    fn write_stderr(&mut self, text: &str) {
        let _ = std::io::stderr().write_all(text.as_bytes());
    }
}

fn main() {
    let mut host = NativeHost;
    let code = p_driver::run_cli(std::env::args().skip(1), &mut host);
    std::process::exit(code);
}
