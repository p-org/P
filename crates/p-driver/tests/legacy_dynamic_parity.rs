#![forbid(unsafe_code)]
//! Legacy Dynamic (263/263) + PortfolioTests (16+2) + Fest Eval Scenario Suites CI Parity.
//!
//! Closes the CI blind spot where static compilation alone was tested on `Tst/RegressionTests/`:
//! 1. All **263 dynamic (`DynamicError` + `Correct`)** cases in `Tst/RegressionTests/` that P 4
//!    accepts (`p4_reason` in `golden_424.json` says why it rejects 13 more):
//!    - **129/129 `DynamicError`** caught by `BugFindingEngine`,
//!    - **130/130 valid `Correct`** pass with 0 bugs across every plan,
//!    - **3/3 quarantined legacy-broken `Correct`** (`Feature5ModuleSystem/Correct/{Elevator,ElevatorMod,OSR}`)
//!      verified to compile and reproduce their documented dynamic failure (matching legacy `.NET` `rc=1`).
//! 2. All **16 valid distributed protocols** in `Tst/PortfolioTests/` plus the 2 valid `.pproj`
//!    sub-projects (`Timer.pproj` & `FailureInjector.pproj`): full `p-driver` -> `p-ir` -> `p-vm`
//!    compilation, bounded deterministic `BugFindingEngine` smoke check, and idempotent `p_syntax::format_p`.
//! 3. All **3 Fest evaluation scenario suites** in `eval/fest-scenario-coverage/` (`ClientServer`,
//!    `Paxos`, `TwoPhaseCommit`) paired with their `Tutorial/` models: compile + `FeedbackPctEngine`
//!    execution + v1 camelCase `ScenarioCoverageReport` JSON verification.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use p_checker::fest::steering::{FeedbackPctConfig, FeedbackPctEngine};
use p_checker::{
    BugFindingEngine, CHECK_SCHEMA_VERSION, CheckConfig, SCENARIO_COVERAGE_VERSION,
    ScenarioCoverageReport, Strategy, TimelineRepr, Verdict,
};
use p_driver::{CompileOptions, Host, HostProjectFs, compile};
use p_project::{LoadOptions, load_project};
use p_syntax::{FormatOptions, format_p};
use p_vm::ForeignRegistry;
use p_vm::compile::compile_program;
use serde::Deserialize;

struct FsHost;

impl Host for FsHost {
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
        let mut out = Vec::new();
        for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            out.push(entry.path().to_string_lossy().into_owned());
        }
        out.sort();
        Ok(out)
    }

    fn canonicalize(&self, path: &str) -> Result<String, String> {
        std::fs::canonicalize(path)
            .map(|p| p.to_string_lossy().into_owned())
            .map_err(|e| e.to_string())
    }

    fn write_file(&mut self, path: &str, contents: &str) -> Result<(), String> {
        let p = Path::new(path);
        if let Some(parent) = p.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(p, contents).map_err(|e| e.to_string())
    }

    fn write_stdout(&mut self, _text: &str) {}
    fn write_stderr(&mut self, _text: &str) {}
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

#[derive(Deserialize)]
struct GoldenManifest {
    total: usize,
    cases: Vec<GoldenCase>,
}

#[derive(Deserialize)]
struct GoldenCase {
    test_dir: String,
    category: String,
    files: Vec<String>,
    expected_ok: bool,
}

/// Legacy `.NET` PChecker also failed these 3 fixtures (`rc=1`) and commented them out in
/// `master:Tst/UnitTests/Core/TestCaseLoader.cs`.
const QUARANTINED_LEGACY_BROKEN_CORRECT: &[&str] = &[
    "Tst/RegressionTests/Feature5ModuleSystem/Correct/Elevator",
    "Tst/RegressionTests/Feature5ModuleSystem/Correct/ElevatorMod",
    "Tst/RegressionTests/Feature5ModuleSystem/Correct/OSR",
];

/// Fixtures whose failure in P 3 is a machine that goes round through its entry code for ever. In
/// P 4 every round is a step of its own, so this is an endless run, which is no bug by itself. The
/// compiler warns about it (`W0102`).
const ENDLESS_ENTRY_LOOP: &[&str] =
    &["Tst/RegressionTests/Liveness/DynamicError/InfiniteLoopInAtomicBlock"];

/// Fixtures that rely on a meaning P 4 changed on purpose, so a bug is expected. `chooseExpr1`
/// asserts `choose(1) == 0` and `choose(10) < 10`, but in P 4 `choose(n)` includes `n`.
const MEANING_CHANGED_IN_P4: &[&str] = &["Tst/RegressionTests/Feature3Exprs/Correct/chooseExpr1"];

/// `Correct` fixtures that must fail in P 4.
fn is_expected_to_fail(test_dir: &str) -> bool {
    QUARANTINED_LEGACY_BROKEN_CORRECT.contains(&test_dir)
        || MEANING_CHANGED_IN_P4.contains(&test_dir)
}

/// Longest-processing-time (LPT) dispatch priority so heavy debug-mode fixtures start at t=0
/// alongside the rest of the suite rather than creating a single-core tail at the end.
fn dispatch_priority(test_dir: &str) -> u8 {
    if test_dir.ends_with("/tooManyChoicesMap") || test_dir.ends_with("/InfiniteLoopInAtomicBlock")
    {
        0
    } else if test_dir.ends_with("/ParamTest") || test_dir.ends_with("/BugRepro") {
        1
    } else {
        2
    }
}

fn format_diags(out: &p_driver::CompileOutput) -> Vec<String> {
    out.diagnostics
        .iter()
        .map(|d| d.render_short(&out.source_map))
        .collect()
}

/// Whether some plan of the fixture fails the way it is known to fail: with a bug, or, for the
/// [`ENDLESS_ENTRY_LOOP`] fixtures, with schedules that are still running at the step bound.
fn any_plan_fails_as_expected(
    test_dir: &str,
    code: &Arc<p_vm::code::Code>,
    registry: &Arc<ForeignRegistry>,
    cfg: &CheckConfig,
) -> bool {
    let endless_loop = ENDLESS_ENTRY_LOOP.contains(&test_dir);
    for plan_idx in 0..code.plans.len() {
        let outcome =
            BugFindingEngine::check_plan(Arc::clone(code), plan_idx, Arc::clone(registry), cfg);
        let failed = if endless_loop {
            outcome.report.verdict == Verdict::Pass
                && outcome.report.exploration.schedules_cut_at_step_bound > 0
        } else {
            outcome.report.bugs_found > 0
        };
        if failed {
            return true;
        }
    }
    false
}

#[test]
fn legacy_dynamic_regression_parity() {
    let start = Instant::now();
    let root = repo_root();
    let manifest_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden_424.json");
    let raw = std::fs::read_to_string(&manifest_path).expect("read golden_424.json");
    let manifest: GoldenManifest = serde_json::from_str(&raw).expect("parse golden_424.json");
    assert_eq!(manifest.total, 424, "expected 424 total regression cases");

    // P 4 also accepts one program that P 3 rejects. Its `Main` takes a parameter, so it cannot
    // run. `regression_parity` compiles it.
    let (accepted_since, mut dynamic_cases): (Vec<&GoldenCase>, Vec<&GoldenCase>) =
        (manifest.cases.iter().filter(|c| c.expected_ok))
            .partition(|c| c.category == "StaticError");
    assert_eq!(accepted_since.len(), 1, "programs that only P 4 accepts");
    assert_eq!(
        dynamic_cases.len(),
        263,
        "expected exactly 263 expected_ok cases (129 DynamicError + 134 Correct)"
    );

    let mut total_dyn_err = 0usize;
    let mut total_correct = 0usize;
    let mut quarantined_count = 0usize;

    for &case in &dynamic_cases {
        match case.category.as_str() {
            "DynamicError" => total_dyn_err += 1,
            "Correct" => {
                total_correct += 1;
                if is_expected_to_fail(&case.test_dir) {
                    quarantined_count += 1;
                }
            }
            other => panic!(
                "unexpected expected_ok category '{other}' for {}",
                case.test_dir
            ),
        }
    }

    assert_eq!(total_dyn_err, 129, "expected 129 DynamicError cases");
    assert_eq!(total_correct, 134, "expected 134 Correct cases");
    assert_eq!(
        quarantined_count, 4,
        "expected 3 legacy-broken Correct fixtures and 1 whose meaning P 4 changed"
    );

    // Schedule heaviest cases first (LPT) so worker threads finish balanced without tail latency.
    dynamic_cases.sort_by_key(|c| dispatch_priority(&c.test_dir));

    let registry = Arc::new(ForeignRegistry::new());

    let quarantine_cfg = CheckConfig {
        schedules: 25,
        max_steps: 2_000,
        seed: 0,
        strategy: Strategy::Random,
        workers: 1,
        shrink_bug_trace: false,
        run_lints: false,
        collect_coverage: false,
        stop_on_first_bug: true,
        ..CheckConfig::default()
    };
    let dyn_err_fast_cfg = CheckConfig {
        schedules: 25,
        max_steps: 2_000,
        seed: 0,
        strategy: Strategy::Random,
        workers: 1,
        shrink_bug_trace: false,
        run_lints: false,
        collect_coverage: false,
        stop_on_first_bug: true,
        ..CheckConfig::default()
    };
    let dyn_err_retry_cfg = CheckConfig {
        schedules: 200,
        max_steps: 10_000,
        seed: 0,
        strategy: Strategy::Random,
        workers: 1,
        liveness_temperature_threshold: Some(100),
        shrink_bug_trace: false,
        run_lints: false,
        collect_coverage: false,
        stop_on_first_bug: true,
        ..CheckConfig::default()
    };
    let correct_cfg = CheckConfig {
        schedules: 10,
        max_steps: 1_000,
        seed: 0,
        strategy: Strategy::Random,
        workers: 1,
        shrink_bug_trace: false,
        run_lints: false,
        collect_coverage: false,
        stop_on_first_bug: true,
        ..CheckConfig::default()
    };

    let next_idx = AtomicUsize::new(0);
    let dyn_err_caught = AtomicUsize::new(0);
    let valid_correct_passed = AtomicUsize::new(0);
    let quarantined_verified = AtomicUsize::new(0);
    let failures: Mutex<Vec<String>> = Mutex::new(Vec::new());

    let worker_count = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(2, 4);

    std::thread::scope(|s| {
        for _ in 0..worker_count {
            s.spawn(|| {
                let worker_host = FsHost;
                loop {
                    let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                    if idx >= dynamic_cases.len() {
                        break;
                    }
                    let case = dynamic_cases[idx];
                    let abs_files: Vec<String> = case
                        .files
                        .iter()
                        .map(|f| root.join(f).to_string_lossy().into_owned())
                        .collect();

                    let compiled = compile(
                        &worker_host,
                        &CompileOptions {
                            pfiles: abs_files,
                            ..Default::default()
                        },
                    );
                    if !compiled.ok || compiled.core_ir.is_none() {
                        failures.lock().unwrap().push(format!(
                            "{} [{}]: compile failed: {:?}",
                            case.test_dir,
                            case.category,
                            format_diags(&compiled)
                        ));
                        continue;
                    }
                    if ENDLESS_ENTRY_LOOP.contains(&case.test_dir.as_str())
                        && !compiled
                            .lints
                            .iter()
                            .any(|d| d.code == Some(p_diag::codes::W_ENTRY_LOOP))
                    {
                        failures
                            .lock()
                            .unwrap()
                            .push(format!("{}: no warning about the endless loop", case.test_dir));
                    }
                    let code = match compile_program(compiled.core_ir.as_ref().unwrap()) {
                        Ok(c) => c,
                        Err(diags) => {
                            failures.lock().unwrap().push(format!(
                                "{} [{}]: bytecode compile failed: {:?}",
                                case.test_dir, case.category, diags
                            ));
                            continue;
                        }
                    };
                    if code.plans.is_empty() {
                        failures.lock().unwrap().push(format!(
                            "{} [{}]: produced 0 runnable plans",
                            case.test_dir, case.category
                        ));
                        continue;
                    }

                    if case.category == "DynamicError" {
                        let caught = any_plan_fails_as_expected(&case.test_dir, &code, &registry, &dyn_err_fast_cfg)
                            || any_plan_fails_as_expected(&case.test_dir, &code, &registry, &dyn_err_retry_cfg);
                        if caught {
                            dyn_err_caught.fetch_add(1, Ordering::Relaxed);
                        } else {
                            failures.lock().unwrap().push(format!(
                                "{} [DynamicError]: missed bug across {} plan(s) even after retry (s=200, max_steps=10000, liveness=100)",
                                case.test_dir,
                                code.plans.len()
                            ));
                        }
                    } else if is_expected_to_fail(&case.test_dir) {
                        if any_plan_fails_as_expected(&case.test_dir, &code, &registry, &quarantine_cfg) {
                            quarantined_verified.fetch_add(1, Ordering::Relaxed);
                        } else {
                            failures.lock().unwrap().push(format!(
                                "{} [Expected to fail]: passed dynamically; update the lists above if that is right",
                                case.test_dir
                            ));
                        }
                    } else {
                        let mut case_ok = true;
                        for plan_idx in 0..code.plans.len() {
                            let outcome = BugFindingEngine::check_plan(
                                Arc::clone(&code),
                                plan_idx,
                                Arc::clone(&registry),
                                &correct_cfg,
                            );
                            if outcome.report.bugs_found > 0 {
                                case_ok = false;
                                let detail = outcome
                                    .report
                                    .bug
                                    .as_ref()
                                    .map(|b| format!("{:?}: {}", b.category, b.message))
                                    .unwrap_or_else(|| "unknown bug".to_string());
                                failures.lock().unwrap().push(format!(
                                    "{} [Correct]: unexpected bug in plan '{}' ({detail})",
                                    case.test_dir, code.plans[plan_idx].name
                                ));
                            }
                        }
                        if case_ok {
                            valid_correct_passed.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
            });
        }
    });

    let failures = failures.into_inner().unwrap();
    let caught = dyn_err_caught.load(Ordering::Relaxed);
    let passed = valid_correct_passed.load(Ordering::Relaxed);
    let quarantined = quarantined_verified.load(Ordering::Relaxed);
    let elapsed = start.elapsed().as_secs_f64();

    eprintln!(
        "[legacy_dynamic_regression_parity] DynamicError={caught}/129, Correct={passed}/130, ExpectedToFail={quarantined}/4 (total={}/263, workers={worker_count}) in {elapsed:.2}s",
        caught + passed + quarantined
    );

    assert!(
        failures.is_empty(),
        "Legacy 263 dynamic regression parity failed on {} case(s) (DynamicError={caught}/129, Correct={passed}/130, ExpectedToFail={quarantined}/4):\n{}",
        failures.len(),
        failures.join("\n")
    );
    assert_eq!(caught, 129, "expected 129/129 DynamicError caught");
    assert_eq!(passed, 130, "expected 130/130 valid Correct passing");
    assert_eq!(
        quarantined, 4,
        "expected all 4 Correct fixtures that must fail to fail"
    );
}

#[test]
fn portfolio_distributed_protocols_compile_and_smoke_check() {
    let start = Instant::now();
    let root = repo_root();
    let host = FsHost;
    let registry = Arc::new(ForeignRegistry::new());
    let fmt_opts = FormatOptions::default();

    const STANDALONE_PORTFOLIO_SUITES: &[(&str, &str)] = &[
        ("BenOr", "Tst/PortfolioTests/BenOr/BenOr.p"),
        ("ChangRob", "Tst/PortfolioTests/ChangRob/ChangRoberts.p"),
        ("DAO", "Tst/PortfolioTests/DAO/DAO.p"),
        ("German", "Tst/PortfolioTests/German/German.p"),
        ("HClock", "Tst/PortfolioTests/HClock/HLC.p"),
        ("Streamlet", "Tst/PortfolioTests/Streamlet/str0.p"),
        ("VoldKV", "Tst/PortfolioTests/VoldKV/VoldChain.p"),
        (
            "2PC/2PCwithBTM",
            "Tst/PortfolioTests/2PC/2PCwithBTM/TwoPC.p",
        ),
        ("Paxos/Paxos", "Tst/PortfolioTests/Paxos/Paxos/Paxos.p"),
        (
            "Paxos/Paxos_map",
            "Tst/PortfolioTests/Paxos/Paxos_map/Paxos_map.p",
        ),
        (
            "Paxos/Paxos_seq",
            "Tst/PortfolioTests/Paxos/Paxos_seq/Paxos_seq.p",
        ),
        (
            "Paxos/paxosV2",
            "Tst/PortfolioTests/Paxos/paxosV2/PaxosV2.p",
        ),
        (
            "Paxos/paxosV3",
            "Tst/PortfolioTests/Paxos/paxosV3/PaxosV3.p",
        ),
        (
            "Paxos/paxosV4",
            "Tst/PortfolioTests/Paxos/paxosV4/PaxosV4.p",
        ),
        (
            "Paxos/paxosV5",
            "Tst/PortfolioTests/Paxos/paxosV5/PaxosV5.p",
        ),
        (
            "Paxos/paxosV5_no_requires",
            "Tst/PortfolioTests/Paxos/paxosV5_no_requires/PaxosV5.p",
        ),
    ];

    const PORTFOLIO_SUBPROJECTS: &[(&str, &str)] = &[
        (
            "2PC/Common/Timer",
            "Tst/PortfolioTests/2PC/TwoPhaseCommit/Common/Timer/Timer.pproj",
        ),
        (
            "2PC/Common/FailureInjector",
            "Tst/PortfolioTests/2PC/TwoPhaseCommit/Common/FailureInjector/FailureInjector.pproj",
        ),
    ];

    // Explicitly documented legacy-broken PortfolioTests (2 excluded from the 16+2 valid suite):
    // 1. `Tst/PortfolioTests/TokenRing/TokenRing.p`: uses removed P 1.x queue-bound syntax
    //    (`machine Node assume 100`) that legacy `.NET` P 2.x also rejected.
    // 2. `Tst/PortfolioTests/2PC/TwoPhaseCommit/TwoPhaseCommit.pproj`: upstream `.pproj` has
    //    broken `<IncludeProject>../Common/{Timer,FailureInjector}/...` relative paths pointing
    //    one directory too high (`Common/` lives at `./Common/` alongside the `.pproj`; both
    //    sub-projects are validated directly in `PORTFOLIO_SUBPROJECTS` above).
    const EXCLUDED_LEGACY_BROKEN_PORTFOLIO_TESTS: &[&str] = &[
        "Tst/PortfolioTests/TokenRing/TokenRing.p",
        "Tst/PortfolioTests/2PC/TwoPhaseCommit/TwoPhaseCommit.pproj",
    ];
    for rel in EXCLUDED_LEGACY_BROKEN_PORTFOLIO_TESTS {
        assert!(
            root.join(rel).is_file(),
            "documented legacy-broken portfolio fixture missing: {rel}"
        );
    }

    assert_eq!(STANDALONE_PORTFOLIO_SUITES.len(), 16);
    assert_eq!(PORTFOLIO_SUBPROJECTS.len(), 2);

    let smoke_cfg = CheckConfig {
        schedules: 3,
        max_steps: 500,
        seed: 42,
        strategy: Strategy::Random,
        workers: 1,
        shrink_bug_trace: false,
        run_lints: false,
        collect_coverage: false,
        stop_on_first_bug: true,
        ..CheckConfig::default()
    };

    let mut failures = Vec::new();
    let mut smoke_checked = 0usize;
    let mut formatted_files = 0usize;

    let mut check_protocol = |label: &str, opts: CompileOptions| {
        let compiled = compile(&host, &opts);
        if !compiled.ok || compiled.core_ir.is_none() {
            failures.push(format!(
                "{label}: compile failed: {:?}",
                format_diags(&compiled)
            ));
            return;
        }

        let p_files = compiled
            .project
            .as_ref()
            .map(|p| p.p_files.clone())
            .unwrap_or_default();
        if p_files.is_empty() {
            failures.push(format!("{label}: resolved 0 .p files"));
            return;
        }

        for path in &p_files {
            let src = match std::fs::read_to_string(path) {
                Ok(s) => s,
                Err(e) => {
                    failures.push(format!("{label}: failed to read '{path}': {e}"));
                    continue;
                }
            };
            match format_p(&src, &fmt_opts) {
                Ok(fmt1) => match format_p(&fmt1, &fmt_opts) {
                    Ok(fmt2) => {
                        if fmt1 != fmt2 {
                            failures
                                .push(format!("{label}: format_p is not idempotent on '{path}'"));
                        } else {
                            formatted_files += 1;
                        }
                    }
                    Err(diags) => {
                        failures.push(format!(
                            "{label}: second format_p pass failed on '{path}': {diags:?}"
                        ));
                    }
                },
                Err(diags) => {
                    failures.push(format!(
                        "{label}: first format_p pass failed on '{path}': {diags:?}"
                    ));
                }
            }
        }

        let core = compiled.core_ir.as_ref().unwrap();
        let code = match compile_program(core) {
            Ok(c) => c,
            Err(diags) => {
                failures.push(format!("{label}: bytecode compile failed: {diags:?}"));
                return;
            }
        };

        if !code.plans.is_empty() {
            let run1 = BugFindingEngine::check_plan(
                Arc::clone(&code),
                0,
                Arc::clone(&registry),
                &smoke_cfg,
            );
            let run2 = BugFindingEngine::check_plan(
                Arc::clone(&code),
                0,
                Arc::clone(&registry),
                &smoke_cfg,
            );
            if run1.report.schedules_explored == 0 {
                failures.push(format!("{label}: smoke check explored 0 schedules"));
                return;
            }
            if run1.report.ok != run2.report.ok
                || run1.report.bugs_found != run2.report.bugs_found
                || run1.report.schedules_explored != run2.report.schedules_explored
            {
                failures.push(format!(
                    "{label}: nondeterministic smoke check with seed=42 (run1: ok={}, bugs={}, s={}; run2: ok={}, bugs={}, s={})",
                    run1.report.ok,
                    run1.report.bugs_found,
                    run1.report.schedules_explored,
                    run2.report.ok,
                    run2.report.bugs_found,
                    run2.report.schedules_explored
                ));
                return;
            }
            smoke_checked += 1;
        }
    };

    for (label, rel) in STANDALONE_PORTFOLIO_SUITES {
        let abs = root.join(rel).to_string_lossy().into_owned();
        check_protocol(
            label,
            CompileOptions {
                pfiles: vec![abs],
                ..Default::default()
            },
        );
    }

    for (label, rel) in PORTFOLIO_SUBPROJECTS {
        let abs = root.join(rel).to_string_lossy().into_owned();
        check_protocol(
            label,
            CompileOptions {
                pproj: Some(abs),
                ..Default::default()
            },
        );
    }

    let elapsed = start.elapsed().as_secs_f64();
    eprintln!(
        "[portfolio_distributed_protocols_compile_and_smoke_check] 16 standalone + 2 subprojects verified ({smoke_checked} smoke-checked, {formatted_files} .p files idempotently formatted) in {elapsed:.2}s"
    );

    assert!(
        failures.is_empty(),
        "PortfolioTests verification failed ({} issue(s)):\n{}",
        failures.len(),
        failures.join("\n")
    );
    assert!(
        smoke_checked >= 16,
        "expected all 16 standalone portfolio protocols to execute a smoke check, got {smoke_checked}"
    );
}

#[test]
fn fest_eval_scenario_suites_compile_and_exercise_feedback_pct() {
    let start = Instant::now();
    let root = repo_root();
    let host = FsHost;
    let fs = HostProjectFs(&host);
    let registry = Arc::new(ForeignRegistry::new());

    struct FestSuiteSpec<'a> {
        name: &'a str,
        tutorial_pproj: &'a str,
        ignore_foreign_files: bool,
        scenarios_p: &'a str,
        test_case: &'a str,
        expected_scenarios: &'a [&'a str],
        impossible_scenario: &'a str,
    }

    let suites = [
        FestSuiteSpec {
            name: "ClientServer",
            tutorial_pproj: "Tutorial/1_ClientServer/ClientServer.pproj",
            ignore_foreign_files: false,
            scenarios_p: "eval/fest-scenario-coverage/scenarios/ClientServer/Scenarios.p",
            test_case: "tcMultipleClients",
            expected_scenarios: &[
                "WithdrawThenResponse",
                "WithdrawError",
                "TwoSuccessfulWithdrawals",
                "ErrorThenSuccess",
                "ImpossibleRespFirst",
            ],
            impossible_scenario: "ImpossibleRespFirst",
        },
        FestSuiteSpec {
            name: "Paxos",
            tutorial_pproj: "Tutorial/5_Paxos/SingleDecreePaxos.pproj",
            ignore_foreign_files: false,
            scenarios_p: "eval/fest-scenario-coverage/scenarios/Paxos/Scenarios.p",
            test_case: "testBasicPaxos2on3",
            expected_scenarios: &["ValueLearned", "TwoLearns", "ImpossibleHighBallot"],
            impossible_scenario: "ImpossibleHighBallot",
        },
        FestSuiteSpec {
            name: "TwoPhaseCommit",
            tutorial_pproj: "Tutorial/2_TwoPhaseCommit/TwoPhaseCommit.pproj",
            ignore_foreign_files: true,
            scenarios_p: "eval/fest-scenario-coverage/scenarios/TwoPhaseCommit/Scenarios.p",
            test_case: "tcSingleClientNoFailure",
            expected_scenarios: &[
                "WriteCommitted",
                "WriteAborted",
                "AbortThenCommit",
                "TwoCommits",
                "ImpossibleCommitFirst",
            ],
            impossible_scenario: "ImpossibleCommitFirst",
        },
    ];

    let fb_cfg = FeedbackPctConfig {
        schedules: 10,
        max_steps: 500,
        // The usual tenfold bound for fair schedules: the tutorials have specs that go from hot to
        // warm and back, and only a cold state resets the liveness threshold (SEMANTICS 5.4).
        max_fair_steps: None,
        seed: 42,
        priority_switch_points: 3,
        timeline_repr: TimelineRepr::Hybrid,
        steering_weight: 2.0,
        ..FeedbackPctConfig::default()
    };

    let mut summary_parts = Vec::with_capacity(suites.len());

    for suite in &suites {
        let pproj_abs = root
            .join(suite.tutorial_pproj)
            .to_string_lossy()
            .into_owned();
        let resolved = load_project(
            &fs,
            &pproj_abs,
            &LoadOptions {
                ignore_foreign_files: suite.ignore_foreign_files,
            },
        )
        .unwrap_or_else(|errs| panic!("{}: failed to load {pproj_abs}: {errs:?}", suite.name));

        let mut pfiles = resolved.p_files;
        pfiles.push(root.join(suite.scenarios_p).to_string_lossy().into_owned());

        let compiled = compile(
            &host,
            &CompileOptions {
                pfiles,
                ..Default::default()
            },
        );
        assert!(
            compiled.ok && compiled.core_ir.is_some(),
            "{}: compile failed with Scenarios.p: {:?}",
            suite.name,
            format_diags(&compiled)
        );

        let code = compile_program(compiled.core_ir.as_ref().unwrap())
            .unwrap_or_else(|diags| panic!("{}: bytecode compile failed: {diags:?}", suite.name));

        let (plan_idx, _) = code.plan_by_name(suite.test_case).unwrap_or_else(|| {
            let available: Vec<&str> = code.plans.iter().map(|p| p.name.as_str()).collect();
            panic!(
                "{}: test case '{}' not found (available: {:?})",
                suite.name, suite.test_case, available
            );
        });

        let fb =
            FeedbackPctEngine::run(Arc::clone(&code), plan_idx, Arc::clone(&registry), &fb_cfg);
        assert_eq!(
            fb.schedules_explored, fb_cfg.schedules,
            "{}: expected {} schedules explored",
            suite.name, fb_cfg.schedules
        );
        assert_eq!(
            fb.bugs_found, 0,
            "{}: expected 0 bugs (unsatisfied scenarios must be exempt from liveness checks), got {:?}",
            suite.name, fb.first_bug_message
        );
        assert_eq!(
            fb.scenario_report.version, SCENARIO_COVERAGE_VERSION,
            "{}: expected ScenarioCoverageReport v1",
            suite.name
        );
        assert_eq!(
            fb.scenario_report.test_case, suite.test_case,
            "{}: test_case mismatch in ScenarioCoverageReport",
            suite.name
        );
        assert_eq!(
            fb.scenario_report.scenarios.len(),
            suite.expected_scenarios.len(),
            "{}: unexpected scenario count in report: {:?}",
            suite.name,
            fb.scenario_report.scenarios
        );

        for &expected_name in suite.expected_scenarios {
            assert!(
                fb.scenario_report
                    .scenarios
                    .iter()
                    .any(|s| s.name == expected_name),
                "{}: missing scenario '{expected_name}' in report",
                suite.name
            );
        }

        let impossible = fb
            .scenario_report
            .scenarios
            .iter()
            .find(|s| s.name == suite.impossible_scenario)
            .expect("impossible scenario entry");
        assert!(
            !impossible.satisfied,
            "{}: impossible scenario '{}' must never be satisfied",
            suite.name, suite.impossible_scenario
        );
        assert!(
            impossible.max_states_visited >= 1 && impossible.monitor_states >= 2,
            "{}: impossible scenario '{}' should record valid state counts: {impossible:?}",
            suite.name,
            suite.impossible_scenario
        );

        let satisfied_count = fb
            .scenario_report
            .scenarios
            .iter()
            .filter(|s| s.satisfied)
            .count();
        assert!(
            satisfied_count >= 1,
            "{}: expected at least 1 scenario satisfied in {} schedules",
            suite.name,
            fb_cfg.schedules
        );

        // Verify exact camelCase v1 JSON schema + round-trip deserialization.
        let json_str = serde_json::to_string_pretty(&fb.scenario_report)
            .expect("serialize ScenarioCoverageReport");
        let val: serde_json::Value =
            serde_json::from_str(&json_str).expect("parse ScenarioCoverageReport JSON");
        assert_eq!(val["version"], 1);
        assert_eq!(val["testCase"], suite.test_case);
        let arr = val["scenarios"].as_array().expect("scenarios JSON array");
        assert_eq!(arr.len(), suite.expected_scenarios.len());
        for entry in arr {
            assert!(entry["name"].is_string());
            assert!(entry["satisfied"].is_boolean());
            assert!(entry["satisfyingSchedules"].is_u64());
            assert!(entry["distinctSatisfyingTimelines"].is_u64());
            assert!(entry["maxStatesVisited"].is_u64());
            assert!(entry["monitorStates"].is_u64());
        }
        let roundtrip: ScenarioCoverageReport =
            serde_json::from_str(&json_str).expect("round-trip ScenarioCoverageReport");
        assert_eq!(roundtrip, fb.scenario_report);

        let check_report = fb.to_check_report().expect("to_check_report");
        assert_eq!(check_report.schema_version, CHECK_SCHEMA_VERSION);
        assert!(check_report.ok, "{}: CheckReport should be ok", suite.name);
        assert!(check_report.scenarios.is_some());

        summary_parts.push(format!(
            "{}({}/{} satisfied, {} timelines, bugs={})",
            suite.name,
            satisfied_count,
            fb.scenario_report.scenarios.len(),
            fb.distinct_timelines,
            fb.bugs_found
        ));
    }

    let elapsed = start.elapsed().as_secs_f64();
    eprintln!(
        "[fest_eval_scenario_suites_compile_and_exercise_feedback_pct] 3/3 Fest eval suites [{}] in {elapsed:.2}s",
        summary_parts.join(", ")
    );
}
