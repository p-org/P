#![forbid(unsafe_code)]
//! Legacy Dynamic (263/263) + PortfolioTests + Fest Eval Scenario Suites CI Parity.
//!
//! Closes the CI blind spot where static compilation alone was tested on `Tst/RegressionTests/`:
//! 1. All **263 dynamic (`DynamicError` + `Correct`)** cases in `Tst/RegressionTests/` that P 4
//!    accepts (`p4_reason` in `golden_424.json` says why it rejects 13 more):
//!    - **129/129 `DynamicError`** caught by `BugFindingEngine`,
//!    - **130/130 valid `Correct`** pass with 0 bugs across every plan,
//!    - **3/3 quarantined legacy-broken `Correct`** (`Feature5ModuleSystem/Correct/{Elevator,ElevatorMod,OSR}`)
//!      verified to compile and reproduce their documented dynamic failure (matching legacy `.NET` `rc=1`).
//! 2. All distributed protocols in `Tst/PortfolioTests/`, 17 files and a project with two libraries:
//!    the verdict of `p check` for every test, with the message and the place of a bug, and idempotent
//!    `p_syntax::format_p`.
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
use p_driver::{CompileOptions, Host, MemHost, compile, run_cli};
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

type KnownBug = (&'static str, &'static str, &'static str);

/// The models of `Tst/PortfolioTests`, with the tests in which the checker finds a bug: the name of
/// the test, its message, and the line of the model. These are faults of the models, and the checker
/// of P 3 finds them at the same places. Only the tests `..WithFailure` are new.
const PORTFOLIO: &[(&str, &[KnownBug])] = &[
    ("2PC/2PCwithBTM/TwoPC.p", &[]),
    (
        "2PC/TwoPhaseCommit",
        &[
            ("tcMultipleClientsNoFailure", OTHER_RECORD, "assert"),
            (
                "tcMultipleClientsWithFailure",
                WAITS,
                "state ConfirmTransaction",
            ),
            ("tcMultipleClientsNoFailureMoreData", OTHER_RECORD, "assert"),
            (
                "tcMultipleClientsWithFailureMoreData",
                WAITS,
                "state ConfirmTransaction",
            ),
            (
                "tcMultipleClientsNoFailureMoreParticipants",
                OTHER_RECORD,
                "assert",
            ),
            (
                "tcMultipleClientsWithFailureMoreParticipants",
                WAITS,
                "state ConfirmTransaction",
            ),
        ],
    ),
    ("BenOr/BenOr.p", &[]),
    ("ChangRob/ChangRoberts.p", &[]),
    ("DAO/DAO.p", &[]),
    ("German/German.p", &[]),
    (
        "HClock/HLC.p",
        &[(
            "Default",
            "assertion failed",
            "assert(choices.size() != 0);",
        )],
    ),
    (
        "Paxos/Paxos/Paxos.p",
        &[(
            "Default",
            "assertion failed",
            "assert(choices.size() != 0);",
        )],
    ),
    (
        "Paxos/Paxos_map/Paxos_map.p",
        &[(
            "Default",
            "assertion failed",
            "assert(choices.size() != 0);",
        )],
    ),
    (
        "Paxos/Paxos_seq/Paxos_seq.p",
        &[(
            "Default",
            "assertion failed",
            "assert(choices.size() != 0);",
        )],
    ),
    ("Paxos/paxosV2/PaxosV2.p", &[]),
    (
        "Paxos/paxosV3/PaxosV3.p",
        &[("Default", "assertion failed", "assert(!decision[n][r][i]);")],
    ),
    ("Paxos/paxosV4/PaxosV4.p", &[]),
    ("Paxos/paxosV5/PaxosV5.p", &[]),
    ("Paxos/paxosV5_no_requires/PaxosV5.p", &[]),
    ("Streamlet/str0.p", &[]),
    ("TokenRing/TokenRing.p", &[]),
    (
        "VoldKV/VoldChain.p",
        &[(
            "Default",
            "duplicate key inserted into map",
            "msg.insertNew(",
        )],
    ),
];
/// Another client has written the same record.
const OTHER_RECORD: &str = "Record read is not same as what was written by the client";
/// The client reads from a participant that failed.
const WAITS: &str =
    "is stuck in state 'ConfirmTransaction', waiting in `receive` for eReadTransResp";

/// Every model file or project below `dir`, as its path from `root`.
fn portfolio_models(root: &Path, dir: &Path, found: &mut Vec<String>) {
    let name = |path: &Path| {
        path.strip_prefix(root)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string()
    };
    if dir.join("p.toml").is_file() {
        return found.push(name(dir));
    }
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            portfolio_models(root, &path, found);
        } else if path.extension().is_some_and(|e| e == "p") {
            found.push(name(&path));
        }
    }
}

#[test]
fn portfolio_models_have_the_expected_verdicts() {
    let root = repo_root().join("Tst/PortfolioTests");
    let mut models = Vec::new();
    portfolio_models(&root, &root, &mut models);
    models.sort();
    let mut expected: Vec<&str> = PORTFOLIO.iter().map(|(model, _)| *model).collect();
    expected.sort();
    assert_eq!(models, expected);

    let wrong = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for (model, expected) in PORTFOLIO {
            let (path, wrong) = (root.join(model), &wrong);
            scope.spawn(move || {
                // A rare bug needs more schedules, and ends the check.
                let schedules = if expected.is_empty() { "300" } else { "2000" };
                let found = portfolio_bugs(&path, schedules);
                let is_right =
                    |((test, message, line), expected): (&(String, String, String), _)| {
                        let (name, text, code): &KnownBug = expected;
                        test == name && message.contains(text) && line.contains(code)
                    };
                if found.len() != expected.len() || !found.iter().zip(*expected).all(is_right) {
                    wrong.lock().unwrap().push(format!("{model}: {found:#?}"));
                }
            });
        }
    });
    let wrong = wrong.into_inner().unwrap();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What `p check` finds in a model: the test, the message, and the line of the model.
fn portfolio_bugs(path: &Path, schedules: &str) -> Vec<(String, String, String)> {
    let mut host = MemHost::new();
    let folder = if path.is_dir() {
        path
    } else {
        path.parent().unwrap()
    };
    add_folder(&mut host, folder);
    for (file, source) in &host.files {
        if file.ends_with(".p") {
            let once = format_p(source, &FormatOptions::default()).unwrap();
            let twice = format_p(&once, &FormatOptions::default()).unwrap();
            assert_eq!(once, twice, "{file}");
        }
    }
    let path = path.to_str().unwrap();
    let args = [
        "check",
        path,
        "-s",
        schedules,
        "--seed",
        "42",
        "--json",
        "--no-shrink",
    ];
    let code = run_cli(args.map(String::from), &mut host);
    let report: serde_json::Value =
        serde_json::from_str(&host.stdout).unwrap_or_else(|_| panic!("{path}: {}", host.stderr));
    let reports = report["reports"].as_array().unwrap();
    assert_eq!(code, if report["ok"] == true { 0 } else { 1 }, "{path}");
    let text = |value: &serde_json::Value| value.as_str().unwrap().to_string();
    let bug = |report: &serde_json::Value| {
        if report["verdict"] == "pass" {
            return None;
        }
        let bug = &report["bug"];
        let source = &host.files[bug["span"]["file"].as_str().unwrap()];
        let line = bug["span"]["line"].as_u64().unwrap() as usize;
        let line = source.lines().nth(line - 1).unwrap().to_string();
        Some((text(&report["test_case"]), text(&bug["message"]), line))
    };
    reports.iter().filter_map(bug).collect()
}

fn add_folder(host: &mut MemHost, folder: &Path) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let name = path.to_string_lossy();
        if path.is_dir() {
            add_folder(host, &path);
        } else if name.ends_with(".p") || name.ends_with("/p.toml") {
            host.add_file(&name, std::fs::read_to_string(&path).unwrap());
        }
    }
}

#[test]
fn fest_eval_scenario_suites_compile_and_exercise_feedback_pct() {
    let start = Instant::now();
    let root = repo_root();
    let registry = Arc::new(ForeignRegistry::new());

    struct FestSuiteSpec<'a> {
        name: &'a str,
        tutorial: &'a str,
        scenarios_p: &'a str,
        test_case: &'a str,
        expected_scenarios: &'a [&'a str],
        impossible_scenario: &'a str,
    }

    let suites = [
        FestSuiteSpec {
            name: "ClientServer",
            tutorial: "1_ClientServer",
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
            tutorial: "5_Paxos",
            scenarios_p: "eval/fest-scenario-coverage/scenarios/Paxos/Scenarios.p",
            test_case: "testBasicPaxos2on3",
            expected_scenarios: &["ValueLearned", "TwoLearns", "ImpossibleHighBallot"],
            impossible_scenario: "ImpossibleHighBallot",
        },
        FestSuiteSpec {
            name: "TwoPhaseCommit",
            tutorial: "2_TwoPhaseCommit",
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
        // The scenarios become a part of the tutorial, in memory.
        let project = root.join("Tutorial").join(suite.tutorial);
        let mut host = MemHost::new();
        add_folder(&mut host, &root.join("Tutorial"));
        let scenarios = std::fs::read_to_string(root.join(suite.scenarios_p)).unwrap();
        let place = project.join("spec/Scenarios.p");
        host.add_file(&place.to_string_lossy(), scenarios);
        let options = CompileOptions {
            pproj: Some(project.to_string_lossy().into_owned()),
            ..Default::default()
        };
        let compiled = compile(&host, &options);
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
