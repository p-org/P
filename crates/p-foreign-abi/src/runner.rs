//! Hardened `--allow-foreign` CLI runner for external Rust `.rs` foreign modules.
//!
//! Security & isolation invariants:
//! 1. **Default-deny gate**: [`prepare_isolated_runner_crate`] and [`run_with_foreign_rs`] both
//!    invoke [`require_allow_foreign`] BEFORE creating any cache directory, touching the
//!    filesystem, or spawning `cargo`/`rustc`.
//! 2. **XDG-isolated content-addressed cache**: generated crates and build artifacts live strictly
//!    under `<cache_dir>/<content_hash>/` and `<cache_dir>/target/` (never polluting any parent
//!    repository).
//! 3. **Explicit empty `[workspace]` header**: every generated `Cargo.toml` starts with
//!    `[workspace]` so Cargo NEVER walks upward into a parent repository workspace.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use p_checker::CheckReport;
use serde::{Deserialize, Serialize};

use crate::{ForeignRunnerOptions, require_allow_foreign};

/// Format tag hashed into every content key so runner template upgrades invalidate old binaries.
const RUNNER_FORMAT_TAG: &str = "p4-foreign-runner-v2";

/// Process-local monotonic counter preventing temp-file races across concurrent threads in the same PID.
static NEXT_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Request describing P inputs and external `.rs` foreign modules to compile and check.
#[derive(Debug, Clone)]
pub struct ForeignRunRequest {
    /// Optional `.pproj` file path (takes precedence over `p_files` when `Some`).
    pub pproj: Option<PathBuf>,
    /// Standalone `.p` source files (used when `pproj` is `None`).
    pub p_files: Vec<PathBuf>,
    /// External Rust `.rs` foreign source files to compile into the isolated runner crate.
    pub foreign_rs_files: Vec<PathBuf>,
    /// Optional explicit test case name (defaults to the first compiled plan).
    pub test_case: Option<String>,
    /// Number of BugFinding schedules to explore.
    pub schedules: usize,
    /// Maximum VM steps per schedule.
    pub max_steps: usize,
    /// Deterministic PRNG seed.
    pub seed: u64,
    /// Optional explicit path to the `crates/p-foreign-abi` crate (defaults to build-time path).
    pub p_foreign_abi_path: Option<PathBuf>,
}

impl Default for ForeignRunRequest {
    fn default() -> Self {
        Self {
            pproj: None,
            p_files: Vec::new(),
            foreign_rs_files: Vec::new(),
            test_case: None,
            schedules: 100,
            max_steps: 10_000,
            seed: 0,
            p_foreign_abi_path: None,
        }
    }
}

/// Prepared isolated Cargo crate inside the XDG cache directory.
#[derive(Debug, Clone)]
pub struct PreparedRunnerCrate {
    /// Deterministic 128-bit lowercase hex content hash over `(foreign_rs_sources, p_sources, crate_paths)`.
    pub content_hash: String,
    /// Package name inside the generated `Cargo.toml`.
    pub package_name: String,
    /// Root cache directory resolved from options / XDG / HOME / temp.
    pub cache_root: PathBuf,
    /// Isolated crate directory `<cache_root>/<content_hash>`.
    pub crate_dir: PathBuf,
    /// Isolated Cargo target directory `<cache_root>/target`.
    pub target_dir: PathBuf,
    /// Path to generated `<crate_dir>/Cargo.toml` (always contains `[workspace]`).
    pub manifest_path: PathBuf,
    /// Path to generated `<crate_dir>/src/main.rs`.
    pub main_rs_path: PathBuf,
    /// Cached runner binary path `<crate_dir>/p4_foreign_runner[.exe]`.
    pub binary_path: PathBuf,
    /// `true` if this content-addressed crate directory already existed before preparation.
    pub cache_hit: bool,
}

/// Result of compiling and executing a P project with external Rust `.rs` foreign files.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForeignRunResult {
    /// `true` iff the check passed (see [`p_checker::CheckReport::ok`]).
    pub ok: bool,
    /// Exit code that `p check` reports for this result.
    pub exit_code: i32,
    /// Name of the executed test case / plan.
    pub test_case: String,
    /// Number of schedules explored by `BugFindingEngine`.
    pub schedules_explored: usize,
    /// Number of bugs found.
    pub bugs_found: usize,
    /// Full canonical `CheckReport` JSON emitted by the isolated runner.
    pub report_json: String,
    /// Path to the isolated crate directory used for this run.
    pub crate_dir: PathBuf,
    /// Deterministic 128-bit content hash for this foreign build.
    pub content_hash: String,
    /// `true` iff the cached runner binary was reused without invoking `cargo build`.
    pub reused_cached_binary: bool,
    /// Captured stderr emitted by the runner process (if any).
    pub stderr: String,
}

/// Resolves the isolated cache directory according to:
/// `opts.cache_dir` -> `$XDG_CACHE_HOME/p4/foreign` -> `$HOME/.cache/p4/foreign` -> `<temp_dir>/p4-foreign-cache`.
pub fn resolve_cache_dir(opts: &ForeignRunnerOptions) -> PathBuf {
    let xdg = std::env::var_os("XDG_CACHE_HOME");
    let home = std::env::var_os("HOME");
    let temp = std::env::temp_dir();
    resolve_cache_dir_with_env(
        opts.cache_dir.as_deref(),
        xdg.as_deref(),
        home.as_deref(),
        &temp,
    )
}

/// Pure helper implementing the cache directory resolution order without mutating process env.
pub fn resolve_cache_dir_with_env(
    explicit: Option<&Path>,
    xdg_cache_home: Option<&OsStr>,
    home: Option<&OsStr>,
    temp_dir: &Path,
) -> PathBuf {
    if let Some(dir) = explicit {
        return dir.to_path_buf();
    }
    if let Some(xdg) = xdg_cache_home
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("p4").join("foreign");
    }
    if let Some(home) = home
        && !home.is_empty()
    {
        return PathBuf::from(home)
            .join(".cache")
            .join("p4")
            .join("foreign");
    }
    temp_dir.join("p4-foreign-cache")
}

/// Deterministic 128-bit dual-lane FNV-1a + SplitMix64 content hasher producing a 32-char hex digest.
struct ContentHasher128 {
    lo: u64,
    hi: u64,
}

impl ContentHasher128 {
    fn new() -> Self {
        Self {
            lo: 0xcbf2_9ce4_8422_2325,
            hi: 0x8422_2325_cbf2_9ce4,
        }
    }

    fn update_bytes(&mut self, bytes: &[u8]) {
        self.update_u64(bytes.len() as u64);
        for &b in bytes {
            self.lo ^= b as u64;
            self.lo = self.lo.wrapping_mul(0x0000_0100_0000_01b3);
            self.hi = self.hi.rotate_left(7) ^ ((b as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
            self.hi = self.hi.wrapping_mul(0xbf58_476d_1ce4_e5b9);
        }
    }

    fn update_str(&mut self, s: &str) {
        self.update_bytes(s.as_bytes());
    }

    fn update_u64(&mut self, v: u64) {
        for b in v.to_le_bytes() {
            self.lo ^= b as u64;
            self.lo = self.lo.wrapping_mul(0x0000_0100_0000_01b3);
            self.hi ^= (b as u64).wrapping_mul(0x94d0_49bb_1331_11eb);
            self.hi = self.hi.rotate_left(13).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn finish_hex(self) -> String {
        let mut a = self.lo ^ self.hi.rotate_left(29);
        a = (a ^ (a >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        a = (a ^ (a >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        a ^= a >> 31;

        let mut b = self.hi ^ a.rotate_left(17);
        b = (b ^ (b >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        b = (b ^ (b >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        b ^= b >> 31;

        format!("{a:016x}{b:016x}")
    }
}

/// Computes the deterministic 128-bit hex content key over foreign `.rs` sources (in exact input
/// registration order), `p-foreign-abi` crate version, `crate_paths`, and any workspace `Cargo.lock`.
///
/// Note: `_p_sources` is intentionally NOT hashed because `.p` / `.pproj` inputs are compiled
/// dynamically at runtime via `--pproj`/`--pfile`, preventing stale cache hits and avoiding
/// unnecessary Cargo rebuilds when only `.p` models change.
pub fn compute_content_hash(
    foreign_rs_sources: &[(String, String)],
    _p_sources: &[(String, String)],
    crate_paths: &[String],
) -> String {
    let mut h = ContentHasher128::new();
    h.update_str(RUNNER_FORMAT_TAG);
    h.update_str(env!("CARGO_PKG_VERSION"));

    // Preserve exact input order so overrides across `foreign_0`, `foreign_1`, ... produce distinct keys.
    h.update_str("foreign_rs");
    h.update_u64(foreign_rs_sources.len() as u64);
    for (name, src) in foreign_rs_sources {
        h.update_str(name);
        h.update_str(src);
    }

    let mut crates_sorted = crate_paths.to_vec();
    crates_sorted.sort();
    h.update_str("crate_paths");
    h.update_u64(crates_sorted.len() as u64);
    for path in &crates_sorted {
        h.update_str(path);
        if let Some(lock_path) = find_workspace_cargo_lock(Path::new(path))
            && let Ok(lock_bytes) = std::fs::read(&lock_path)
        {
            h.update_str("cargo_lock");
            h.update_bytes(&lock_bytes);
        }
    }

    h.finish_hex()
}

/// Prepares an isolated, content-addressed Cargo crate inside the XDG cache directory for the
/// requested external `.rs` foreign modules.
///
/// Security: immediately fails with [`require_allow_foreign`] if `opts.allow_foreign == false`,
/// creating zero directories or files.
pub fn prepare_isolated_runner_crate(
    req: &ForeignRunRequest,
    opts: &ForeignRunnerOptions,
) -> Result<PreparedRunnerCrate, String> {
    // MANDATORY default-deny security gate BEFORE touching the filesystem!
    require_allow_foreign(opts)?;

    if req.foreign_rs_files.is_empty() {
        return Err("at least one Rust foreign `.rs` file is required".to_string());
    }
    if req.pproj.is_none() && req.p_files.is_empty() {
        return Err("either `pproj` or at least one `.p` file must be specified".to_string());
    }

    // Load & validate foreign `.rs` files in exact registration order.
    let mut foreign_rs_sources: Vec<(String, String)> =
        Vec::with_capacity(req.foreign_rs_files.len());
    for path in &req.foreign_rs_files {
        if path.extension().and_then(OsStr::to_str) != Some("rs") {
            return Err(format!(
                "foreign file '{}' must have a `.rs` extension (only Rust foreign code is supported in P 4.0)",
                path.display()
            ));
        }
        let content = std::fs::read_to_string(path)
            .map_err(|e| format!("failed to read Rust foreign file '{}': {e}", path.display()))?;
        let file_label = path
            .file_name()
            .and_then(OsStr::to_str)
            .unwrap_or("foreign.rs")
            .to_string();
        foreign_rs_sources.push((file_label, content));
    }

    let abi_crate_path = resolve_p_foreign_abi_path(req.p_foreign_abi_path.as_deref())?;
    let abi_crate_str = abi_crate_path.to_string_lossy().into_owned();
    let crate_paths = vec![abi_crate_str.clone()];

    // `.p` / `.pproj` paths are resolved dynamically at runtime (including directories in `p_files`).
    let content_hash = compute_content_hash(&foreign_rs_sources, &[], &crate_paths);
    let short_hash = &content_hash[..16];
    let package_name = format!("p4_foreign_runner_{short_hash}");

    let cache_root = resolve_cache_dir(opts);
    let crate_dir = cache_root.join(&content_hash);
    let target_dir = cache_root.join("target");
    let src_dir = crate_dir.join("src");
    let manifest_path = crate_dir.join("Cargo.toml");
    let main_rs_path = src_dir.join("main.rs");
    let binary_path = crate_dir.join(format!("p4_foreign_runner{}", std::env::consts::EXE_SUFFIX));

    let cache_hit = manifest_path.is_file() && main_rs_path.is_file();

    std::fs::create_dir_all(&src_dir).map_err(|e| {
        format!(
            "failed to create isolated foreign runner directory '{}': {e}",
            src_dir.display()
        )
    })?;

    // Write Cargo.toml with explicit empty `[workspace]` header so Cargo NEVER walks up into any parent workspace.
    let cargo_toml = format!(
        "# Auto-generated isolated P 4.0 foreign runner crate (hash: {content_hash}).\n\
         # Explicit empty [workspace] table prevents Cargo from inheriting any parent workspace.\n\
         [workspace]\n\n\
         [package]\n\
         name = \"{package_name}\"\n\
         version = \"0.1.0\"\n\
         edition = \"2024\"\n\n\
         [dependencies]\n\
         p-foreign-abi = {{ path = \"{}\" }}\n",
        escape_toml_string(&abi_crate_str),
    );
    write_if_changed(&manifest_path, &cargo_toml)?;

    // Copy workspace Cargo.lock into isolated crate directory if available so `--offline` resolves cleanly.
    if let Some(src_lock) = find_workspace_cargo_lock(&abi_crate_path) {
        let dst_lock = crate_dir.join("Cargo.lock");
        if let Ok(lock_bytes) = std::fs::read(&src_lock) {
            let needs_write = std::fs::read(&dst_lock)
                .map(|existing| existing != lock_bytes)
                .unwrap_or(true);
            if needs_write {
                let _ = std::fs::write(&dst_lock, &lock_bytes);
            }
        }
    }

    // Write each user `.rs` file into `src/foreign_<idx>.rs`.
    let mut mod_decls = String::new();
    let mut register_calls = String::new();
    for (idx, (_, src)) in foreign_rs_sources.iter().enumerate() {
        let mod_name = format!("foreign_{idx}");
        let mod_path = src_dir.join(format!("{mod_name}.rs"));
        write_if_changed(&mod_path, src)?;
        mod_decls.push_str(&format!("#[allow(dead_code)]\nmod {mod_name};\n"));
        if has_register_foreign_fn(src) {
            register_calls.push_str(&format!(
                "    builder = {mod_name}::register_foreign(builder);\n"
            ));
        }
    }

    // Write isolated runner `src/main.rs`.
    let main_rs = generate_runner_main_rs(&mod_decls, &register_calls);
    write_if_changed(&main_rs_path, &main_rs)?;

    Ok(PreparedRunnerCrate {
        content_hash,
        package_name,
        cache_root,
        crate_dir,
        target_dir,
        manifest_path,
        main_rs_path,
        binary_path,
        cache_hit,
    })
}

/// RAII cleanup guard for temporary per-invocation files.
struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Compiles (with caching) and executes the isolated Rust foreign runner for `req`.
///
/// Security: immediately fails with [`require_allow_foreign`] if `opts.allow_foreign == false`,
/// creating zero cache directories or files and invoking zero external processes.
pub fn run_with_foreign_rs(
    req: &ForeignRunRequest,
    opts: &ForeignRunnerOptions,
) -> Result<ForeignRunResult, String> {
    // MANDATORY default-deny security gate BEFORE any filesystem or process activity!
    require_allow_foreign(opts)?;

    let prepared = prepare_isolated_runner_crate(req, opts)?;
    let reused_cached_binary = if prepared.binary_path.is_file() {
        true
    } else {
        build_isolated_runner(&prepared)?;
        false
    };

    // Write structured CheckReport JSON to a dedicated temp file so user foreign `println!` on
    // stdout can NEVER corrupt JSON parsing.
    let report_seq = NEXT_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let report_path = prepared
        .crate_dir
        .join(format!("report.{}.{report_seq}.json", std::process::id()));
    let _report_guard = TempFileGuard(report_path.clone());

    // Execute the compiled isolated runner binary with CLI arguments.
    let mut cmd = Command::new(&prepared.binary_path);
    if let Some(ref pproj) = req.pproj {
        let abs = std::fs::canonicalize(pproj).unwrap_or_else(|_| pproj.clone());
        cmd.arg("--pproj").arg(abs);
    } else {
        for pfile in &req.p_files {
            let abs = std::fs::canonicalize(pfile).unwrap_or_else(|_| pfile.clone());
            cmd.arg("--pfile").arg(abs);
        }
    }
    if let Some(ref tc) = req.test_case {
        cmd.arg("--test-case").arg(tc);
    }
    cmd.arg("--schedules").arg(req.schedules.to_string());
    cmd.arg("--max-steps").arg(req.max_steps.to_string());
    cmd.arg("--seed").arg(req.seed.to_string());
    cmd.arg("--report-out").arg(&report_path);

    let output = cmd.output().map_err(|e| {
        format!(
            "failed to execute isolated foreign runner '{}': {e}",
            prepared.binary_path.display()
        )
    })?;

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();

    let report_json = std::fs::read_to_string(&report_path)
        .map(|s| s.trim().to_string())
        .unwrap_or_default();

    if report_json.is_empty() {
        return Err(format!(
            "isolated foreign runner exited with status {:?} without writing report JSON; stdout:\n{stdout}\nstderr:\n{stderr}",
            output.status.code()
        ));
    }

    let report: CheckReport = serde_json::from_str(&report_json).map_err(|e| {
        format!(
            "failed to parse CheckReport JSON from isolated foreign runner: {e}\nreport:\n{report_json}\nstdout:\n{stdout}\nstderr:\n{stderr}"
        )
    })?;

    Ok(ForeignRunResult {
        ok: report.ok,
        exit_code: p_checker::exit_code_for([&report]),
        test_case: report.test_case,
        schedules_explored: report.schedules_explored,
        bugs_found: report.bugs_found,
        report_json,
        crate_dir: prepared.crate_dir,
        content_hash: prepared.content_hash,
        reused_cached_binary,
        stderr,
    })
}

fn build_isolated_runner(prepared: &PreparedRunnerCrate) -> Result<(), String> {
    let try_build = |offline: bool| -> Result<std::process::Output, String> {
        let mut cmd = Command::new("cargo");
        cmd.arg("build")
            .arg("--manifest-path")
            .arg(&prepared.manifest_path)
            .arg("--target-dir")
            .arg(&prepared.target_dir);
        if offline {
            cmd.arg("--offline");
        }
        // Prevent Cargo from inheriting any parent repository's CARGO_TARGET_DIR.
        cmd.env_remove("CARGO_TARGET_DIR");
        cmd.current_dir(&prepared.crate_dir);
        cmd.output()
            .map_err(|e| format!("failed to invoke `cargo build` for foreign runner: {e}"))
    };

    let mut output = try_build(true)?;
    if !output.status.success() {
        let stderr_offline = String::from_utf8_lossy(&output.stderr);
        if stderr_offline.contains("--offline")
            || stderr_offline.contains("no matching package named")
            || stderr_offline.contains("failed to get")
        {
            output = try_build(false)?;
        }
    }

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "isolated foreign runner `cargo build` failed (exit {:?}):\n{stderr}",
            output.status.code()
        ));
    }

    let built_bin = prepared.target_dir.join("debug").join(format!(
        "{}{}",
        prepared.package_name,
        std::env::consts::EXE_SUFFIX
    ));
    if !built_bin.is_file() {
        return Err(format!(
            "expected compiled foreign runner binary at '{}', but it was not produced",
            built_bin.display()
        ));
    }

    // Copy into the content-addressed crate directory with a PID + monotonic sequence temp name
    // so concurrent threads in the same process never clobber each other before atomic rename.
    let seq = NEXT_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_bin = prepared.crate_dir.join(format!(
        "p4_foreign_runner.tmp.{}.{seq}",
        std::process::id()
    ));
    std::fs::copy(&built_bin, &tmp_bin).map_err(|e| {
        format!(
            "failed to stage foreign runner binary from '{}' to '{}': {e}",
            built_bin.display(),
            tmp_bin.display()
        )
    })?;
    std::fs::rename(&tmp_bin, &prepared.binary_path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp_bin);
        format!(
            "failed to finalize cached foreign runner binary '{}': {e}",
            prepared.binary_path.display()
        )
    })?;

    Ok(())
}

fn find_workspace_cargo_lock(start: &Path) -> Option<PathBuf> {
    start.ancestors().find_map(|dir| {
        let candidate = dir.join("Cargo.lock");
        candidate.is_file().then_some(candidate)
    })
}

fn resolve_p_foreign_abi_path(explicit: Option<&Path>) -> Result<PathBuf, String> {
    let raw = match explicit {
        Some(p) => p.to_path_buf(),
        None => PathBuf::from(env!("CARGO_MANIFEST_DIR")),
    };
    let manifest = raw.join("Cargo.toml");
    if !manifest.is_file() {
        return Err(format!(
            "p-foreign-abi crate directory '{}' does not contain Cargo.toml",
            raw.display()
        ));
    }
    Ok(std::fs::canonicalize(&raw).unwrap_or(raw))
}

fn write_if_changed(path: &Path, content: &str) -> Result<(), String> {
    if let Ok(existing) = std::fs::read_to_string(path)
        && existing == content
    {
        return Ok(());
    }
    std::fs::write(path, content).map_err(|e| format!("failed to write '{}': {e}", path.display()))
}

/// Escapes all TOML 1.0 basic-string special and control characters (`\b`, `\t`, `\n`, `\f`,
/// `\r`, `\\`, `\"`, and any char `< 0x20` or `0x7F` as `\u00XX`).
pub fn escape_toml_string(s: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\u{0008}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{000C}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) < 0x20 || (c as u32) == 0x7F => {
                let _ = write!(out, "\\u{:04X}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

/// Detects whether a Rust source file defines a public `pub fn register_foreign(` entry point,
/// ignoring `//` line comments, nested `/* ... */` block comments, and string/char literals.
pub fn has_register_foreign_fn(src: &str) -> bool {
    let stripped = strip_rust_comments_and_strings(src);
    let tokens = tokenize_rust_mini(&stripped);
    tokens.windows(4).any(|w| {
        matches!(
            w,
            [
                MiniTok::Ident("pub"),
                MiniTok::Ident("fn"),
                MiniTok::Ident("register_foreign"),
                MiniTok::LParen
            ]
        )
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MiniTok<'a> {
    Ident(&'a str),
    LParen,
    Other,
}

fn tokenize_rust_mini(src: &str) -> Vec<MiniTok<'_>> {
    let bytes = src.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            tokens.push(MiniTok::Ident(&src[start..i]));
        } else if b == b'(' {
            tokens.push(MiniTok::LParen);
            i += 1;
        } else {
            tokens.push(MiniTok::Other);
            // Advance by one full UTF-8 char.
            let ch = src[i..].chars().next().unwrap();
            i += ch.len_utf8();
        }
    }
    tokens
}

fn strip_rust_comments_and_strings(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    let mut prev_was_ident = false;

    while i < bytes.len() {
        // 1. Line comment `// ...`
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            out.push(' ');
            prev_was_ident = false;
            continue;
        }

        // 2. Nested block comment `/* ... */`
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            let mut depth = 1usize;
            while i < bytes.len() && depth > 0 {
                if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            out.push(' ');
            prev_was_ident = false;
            continue;
        }

        // 3. Raw string literal `r"..."`, `r#"..."#`, `br#"..."#`, `cr#"..."#`
        if !prev_was_ident && let Some(next_i) = try_consume_raw_string(bytes, i) {
            i = next_i;
            out.push_str("\"\"");
            prev_was_ident = false;
            continue;
        }

        // 4. Normal / byte / C string literal `"..."`, `b"..."`, `c"..."`
        if bytes[i] == b'"'
            || (!prev_was_ident
                && matches!(bytes[i], b'b' | b'c')
                && bytes.get(i + 1) == Some(&b'"'))
        {
            if bytes[i] != b'"' {
                i += 1;
            }
            i += 1; // opening `"`
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i = (i + 2).min(bytes.len());
                } else if bytes[i] == b'"' {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            out.push_str("\"\"");
            prev_was_ident = false;
            continue;
        }

        // 5. Char / byte literal `'a'`, `'\''`, `b'\''` (without clobbering lifetimes `'a`)
        if let Some(next_i) = try_consume_char_literal(src, bytes, i, prev_was_ident) {
            i = next_i;
            out.push_str("\"\"");
            prev_was_ident = false;
            continue;
        }

        let ch = src[i..].chars().next().unwrap();
        out.push(ch);
        prev_was_ident = ch.is_ascii_alphanumeric() || ch == '_';
        i += ch.len_utf8();
    }

    out
}

fn try_consume_raw_string(bytes: &[u8], start: usize) -> Option<usize> {
    let mut i = start;
    if matches!(bytes[i], b'b' | b'c') {
        i += 1;
    }
    if bytes.get(i) != Some(&b'r') {
        return None;
    }
    i += 1;
    let mut hashes = 0usize;
    while bytes.get(i) == Some(&b'#') {
        hashes += 1;
        i += 1;
    }
    if bytes.get(i) != Some(&b'"') {
        return None;
    }
    i += 1; // opening `"`
    while i < bytes.len() {
        if bytes[i] == b'"' {
            let mut matched = 0usize;
            while matched < hashes && bytes.get(i + 1 + matched) == Some(&b'#') {
                matched += 1;
            }
            if matched == hashes {
                return Some(i + 1 + hashes);
            }
        }
        i += 1;
    }
    Some(bytes.len())
}

fn try_consume_char_literal(
    src: &str,
    bytes: &[u8],
    start: usize,
    prev_was_ident: bool,
) -> Option<usize> {
    let mut i = start;
    if !prev_was_ident && bytes[i] == b'b' && bytes.get(i + 1) == Some(&b'\'') {
        i += 1;
    }
    if bytes.get(i) != Some(&b'\'') {
        return None;
    }
    let after_open = i + 1;
    if after_open >= bytes.len() {
        return None;
    }
    if bytes[after_open] == b'\\' {
        // Escaped char literal: scan until closing `'` on same line.
        let mut j = after_open + 1;
        if j < bytes.len() {
            j += 1;
        }
        while j < bytes.len() && bytes[j] != b'\'' && bytes[j] != b'\n' && bytes[j] != b'\r' {
            j += 1;
        }
        if bytes.get(j) == Some(&b'\'') {
            return Some(j + 1);
        }
        return None;
    }
    let ch = src[after_open..].chars().next()?;
    if ch == '\'' || ch == '\n' || ch == '\r' {
        return None;
    }
    let close_idx = after_open + ch.len_utf8();
    if bytes.get(close_idx) == Some(&b'\'') {
        Some(close_idx + 1)
    } else {
        None
    }
}

fn generate_runner_main_rs(mod_decls: &str, register_calls: &str) -> String {
    format!(
        "#![forbid(unsafe_code)]\n\
         //! Auto-generated isolated P 4.0 foreign runner.\n\n\
         {mod_decls}\n\
         fn main() {{\n\
             let args: Vec<String> = std::env::args().skip(1).collect();\n\
             let mut pproj: Option<String> = None;\n\
             let mut pfiles: Vec<String> = Vec::new();\n\
             let mut test_case: Option<String> = None;\n\
             let mut report_out: Option<String> = None;\n\
             let mut schedules: usize = 100;\n\
             let mut max_steps: usize = 10_000;\n\
             let mut seed: u64 = 0;\n\n\
             let mut i = 0usize;\n\
             while i < args.len() {{\n\
                 match args[i].as_str() {{\n\
                     \"--pproj\" => {{\n\
                         pproj = args.get(i + 1).cloned();\n\
                         i += 2;\n\
                     }}\n\
                     \"--pfile\" => {{\n\
                         if let Some(p) = args.get(i + 1) {{\n\
                             pfiles.push(p.clone());\n\
                         }}\n\
                         i += 2;\n\
                     }}\n\
                     \"--test-case\" => {{\n\
                         test_case = args.get(i + 1).cloned();\n\
                         i += 2;\n\
                     }}\n\
                     \"--report-out\" => {{\n\
                         report_out = args.get(i + 1).cloned();\n\
                         i += 2;\n\
                     }}\n\
                     \"--schedules\" => {{\n\
                         if let Some(v) = args.get(i + 1).and_then(|s| s.parse().ok()) {{\n\
                             schedules = v;\n\
                         }}\n\
                         i += 2;\n\
                     }}\n\
                     \"--max-steps\" => {{\n\
                         if let Some(v) = args.get(i + 1).and_then(|s| s.parse().ok()) {{\n\
                             max_steps = v;\n\
                         }}\n\
                         i += 2;\n\
                     }}\n\
                     \"--seed\" => {{\n\
                         if let Some(v) = args.get(i + 1).and_then(|s| s.parse().ok()) {{\n\
                             seed = v;\n\
                         }}\n\
                         i += 2;\n\
                     }}\n\
                     other => {{\n\
                         eprintln!(\"unrecognized runner flag: {{other}}\");\n\
                         std::process::exit(2);\n\
                     }}\n\
                 }}\n\
             }}\n\n\
             #[allow(unused_mut)]\n\
             let mut builder = p_foreign_abi::ForeignSdkBuilder::new();\n\
         {register_calls}\
             let registry = builder.build();\n\n\
             let harness = match pproj {{\n\
                 Some(ref p) => p_foreign_abi::ForeignCheckHarness::from_pproj(p, registry),\n\
                 None => p_foreign_abi::ForeignCheckHarness::from_pfiles(&pfiles, registry),\n\
             }};\n\
             let harness = match harness {{\n\
                 Ok(h) => h,\n\
                 Err(e) => {{\n\
                     eprintln!(\"{{e}}\");\n\
                     std::process::exit(2);\n\
                 }}\n\
             }};\n\n\
             let config = p_foreign_abi::CheckConfig {{\n\
                 schedules,\n\
                 max_steps,\n\
                 seed,\n\
                 ..p_foreign_abi::CheckConfig::default()\n\
             }};\n\n\
             let report = if let Some(ref tc) = test_case {{\n\
                 match harness.check_bugfinding(Some(tc.as_str()), &config) {{\n\
                     Ok(o) => o.report,\n\
                     Err(e) => {{\n\
                         eprintln!(\"{{e}}\");\n\
                         std::process::exit(2);\n\
                     }}\n\
                 }}\n\
             }} else {{\n\
                 let plan_names: Vec<String> = harness\n\
                     .plan_names()\n\
                     .into_iter()\n\
                     .map(String::from)\n\
                     .collect();\n\
                 if plan_names.is_empty() {{\n\
                     eprintln!(\"compiled P project contains no test plans\");\n\
                     std::process::exit(2);\n\
                 }} else if plan_names.len() == 1 {{\n\
                     match harness.check_bugfinding(None, &config) {{\n\
                         Ok(o) => o.report,\n\
                         Err(e) => {{\n\
                             eprintln!(\"{{e}}\");\n\
                             std::process::exit(2);\n\
                         }}\n\
                     }}\n\
                 }} else {{\n\
                     let outcomes = harness.check_all_bugfinding(&config);\n\
                     let total_schedules: usize =\n\
                         outcomes.iter().map(|o| o.report.schedules_explored).sum();\n\
                     let total_bugs: usize =\n\
                         outcomes.iter().map(|o| o.report.bugs_found).sum();\n\
                     if let Some(failed) = outcomes.iter().find(|o| !o.report.ok) {{\n\
                         let mut r = failed.report.clone();\n\
                         r.schedules_explored = total_schedules;\n\
                         r.bugs_found = total_bugs.max(1);\n\
                         r\n\
                     }} else {{\n\
                         let mut r = outcomes.into_iter().next().unwrap().report;\n\
                         r.ok = true;\n\
                         r.test_case = plan_names.join(\", \");\n\
                         r.schedules_explored = total_schedules;\n\
                         r.bugs_found = 0;\n\
                         r\n\
                     }}\n\
                 }}\n\
             }};\n\n\
             let json = p_foreign_abi::serde_json::to_string(&report)\n\
                 .expect(\"CheckReport serialization cannot fail\");\n\
             if let Some(ref out_path) = report_out {{\n\
                 if let Err(e) = std::fs::write(out_path, &json) {{\n\
                     eprintln!(\"failed to write report to '{{out_path}}': {{e}}\");\n\
                     std::process::exit(2);\n\
                 }}\n\
             }} else {{\n\
                 println!(\"{{json}}\");\n\
             }}\n\
             if report.ok {{\n\
                 std::process::exit(0);\n\
             }} else {{\n\
                 std::process::exit(1);\n\
             }}\n\
         }}\n"
    )
}
