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

use p_checker::CheckReport;
use serde::{Deserialize, Serialize};

use crate::{ForeignRunnerOptions, require_allow_foreign};

/// Format tag hashed into every content key so runner template upgrades invalidate old binaries.
const RUNNER_FORMAT_TAG: &str = "p4-foreign-runner-v2";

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

/// Computes the deterministic 128-bit hex content key over `(foreign_rs_sources, p_sources, crate_paths)`.
pub fn compute_content_hash(
    foreign_rs_sources: &[(String, String)],
    p_sources: &[(String, String)],
    crate_paths: &[String],
) -> String {
    let mut h = ContentHasher128::new();
    h.update_str(RUNNER_FORMAT_TAG);

    let mut rs_sorted = foreign_rs_sources.to_vec();
    rs_sorted.sort();
    h.update_str("foreign_rs");
    h.update_u64(rs_sorted.len() as u64);
    for (name, src) in &rs_sorted {
        h.update_str(name);
        h.update_str(src);
    }

    let mut p_sorted = p_sources.to_vec();
    p_sorted.sort();
    h.update_str("p_sources");
    h.update_u64(p_sorted.len() as u64);
    for (name, src) in &p_sorted {
        h.update_str(name);
        h.update_str(src);
    }

    let mut crates_sorted = crate_paths.to_vec();
    crates_sorted.sort();
    h.update_str("crate_paths");
    h.update_u64(crates_sorted.len() as u64);
    for path in &crates_sorted {
        h.update_str(path);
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

    // Load & validate foreign `.rs` files.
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

    // Load P input sources for deterministic content hashing.
    let mut p_sources: Vec<(String, String)> = Vec::new();
    if let Some(ref pproj) = req.pproj {
        let content = std::fs::read_to_string(pproj)
            .map_err(|e| format!("failed to read .pproj '{}': {e}", pproj.display()))?;
        let key = std::fs::canonicalize(pproj)
            .unwrap_or_else(|_| pproj.clone())
            .to_string_lossy()
            .into_owned();
        p_sources.push((key, content));
    }
    for pfile in &req.p_files {
        let content = std::fs::read_to_string(pfile)
            .map_err(|e| format!("failed to read P file '{}': {e}", pfile.display()))?;
        let key = std::fs::canonicalize(pfile)
            .unwrap_or_else(|_| pfile.clone())
            .to_string_lossy()
            .into_owned();
        p_sources.push((key, content));
    }

    let abi_crate_path = resolve_p_foreign_abi_path(req.p_foreign_abi_path.as_deref())?;
    let abi_crate_str = abi_crate_path.to_string_lossy().into_owned();
    let crate_paths = vec![abi_crate_str.clone()];

    let content_hash = compute_content_hash(&foreign_rs_sources, &p_sources, &crate_paths);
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
    if let Some(workspace_root) = abi_crate_path.parent().and_then(Path::parent) {
        let src_lock = workspace_root.join("Cargo.lock");
        let dst_lock = crate_dir.join("Cargo.lock");
        if src_lock.is_file() && !dst_lock.is_file() {
            let _ = std::fs::copy(&src_lock, &dst_lock);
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

    let output = cmd.output().map_err(|e| {
        format!(
            "failed to execute isolated foreign runner '{}': {e}",
            prepared.binary_path.display()
        )
    })?;

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();

    if stdout.is_empty() {
        return Err(format!(
            "isolated foreign runner exited with status {:?} and empty stdout; stderr:\n{stderr}",
            output.status.code()
        ));
    }

    let report: CheckReport = serde_json::from_str(&stdout).map_err(|e| {
        format!(
            "failed to parse CheckReport JSON from isolated foreign runner: {e}\nstdout:\n{stdout}\nstderr:\n{stderr}"
        )
    })?;

    Ok(ForeignRunResult {
        ok: report.ok,
        exit_code: p_checker::exit_code_for([&report]),
        test_case: report.test_case,
        schedules_explored: report.schedules_explored,
        bugs_found: report.bugs_found,
        report_json: stdout,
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

    // Copy into the content-addressed crate directory so future runs hit the cache immediately.
    let tmp_bin = prepared
        .crate_dir
        .join(format!("p4_foreign_runner.tmp.{}", std::process::id()));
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

fn escape_toml_string(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn has_register_foreign_fn(src: &str) -> bool {
    src.lines().any(|line| {
        let trimmed = line.trim();
        !trimmed.starts_with("//") && trimmed.contains("fn register_foreign")
    })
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
             }};\n\
             let outcome = match harness.check_bugfinding(test_case.as_deref(), &config) {{\n\
                 Ok(o) => o,\n\
                 Err(e) => {{\n\
                     eprintln!(\"{{e}}\");\n\
                     std::process::exit(2);\n\
                 }}\n\
             }};\n\n\
             let json = p_foreign_abi::serde_json::to_string(&outcome.report)\n\
                 .expect(\"CheckReport serialization cannot fail\");\n\
             println!(\"{{json}}\");\n\
             if outcome.report.ok {{\n\
                 std::process::exit(0);\n\
             }} else {{\n\
                 std::process::exit(1);\n\
             }}\n\
         }}\n"
    )
}
