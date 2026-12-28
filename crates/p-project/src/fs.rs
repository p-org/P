//! Zero-I/O filesystem abstraction for `p-project`.
//!
//! Keeping `ProjectFs` inside `p-project` avoids any dependency on `p-driver` or `std::fs`,
//! preserving the pure zero-I/O WASM-safe crate DAG.

/// Host-abstracted filesystem interface for resolving `.pproj` manifests and `.p` files.
pub trait ProjectFs {
    /// Reads a UTF-8 text file at `path`.
    fn read_to_string(&self, path: &str) -> Result<String, String>;
    /// Returns true if `path` exists (file or directory).
    fn exists(&self, path: &str) -> bool;
    /// Returns true if `path` is a directory.
    fn is_dir(&self, path: &str) -> bool;
    /// Returns deterministically sorted direct child paths inside `dir`.
    fn read_dir(&self, dir: &str) -> Result<Vec<String>, String>;
    /// Returns a normalized/canonical path string suitable for deduplication and cycle detection.
    fn canonicalize(&self, path: &str) -> Result<String, String>;
}
