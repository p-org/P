//! Pure `p check` command driver wired over [`Host`], `p-vm`, `p-checker`, and the 4 pure report views.

use std::sync::Arc;

use p_checker::explicit::auto::{
    MutationReport, run_auto_with_reduction_and_context, run_mutation_check,
};
use p_checker::explicit::dpor::{ActorDporReduction, run_source_set_dpor_with_context};
use p_checker::explicit::engine::ExplicitEngine;
use p_checker::explicit::symmetry::{ChooseSymmetryReduction, CompositeReduction};
use p_checker::fest::steering::{FeedbackPctConfig, FeedbackPctEngine};
use p_checker::{
    BugFindingEngine, CHECK_SCHEMA_VERSION, CheckConfig, CheckOutcome, CheckReport, ExecutionTrace,
    ExplicitConfig, ExplicitMode, NotEvaluated, ProgressEvent, StateKeyMode, Strategy,
    TimelineRepr, Verdict, exit_code_for,
};
use p_diag::Severity;
use p_span::SourceMap;
use p_vm::ForeignRegistry;
use p_vm::compile::compile_program;
use serde::Serialize;

use crate::compile::{CompileOptions, compile};
use crate::host::Host;
use crate::report::{
    render_check_json, render_check_text, render_legacy_outputs_with_strategy,
    render_mermaid_sequence, render_ndjson_final, render_ndjson_progress, sanitize_mermaid_label,
};

/// Parsed CLI options for `p check`.
#[derive(Debug, Clone)]
pub struct CheckCliOptions {
    pub compile: CompileOptions,
    pub list_tests: bool,
    pub test_case: Option<String>,
    pub mode: String,
    pub config: CheckConfig,
    pub explicit: ExplicitConfig,
    pub feedback_pct: FeedbackPctConfig,
    pub mutation: bool,
    pub json: bool,
    pub ndjson: bool,
    pub mermaid: bool,
    pub legacy_output: bool,
    pub out_dir: Option<String>,
}

impl Default for CheckCliOptions {
    fn default() -> Self {
        Self {
            compile: CompileOptions::default(),
            list_tests: false,
            test_case: None,
            mode: "bugfinding".to_string(),
            config: CheckConfig::default(),
            explicit: ExplicitConfig::default(),
            feedback_pct: FeedbackPctConfig::default(),
            mutation: false,
            json: false,
            ndjson: false,
            mermaid: false,
            legacy_output: false,
            out_dir: None,
        }
    }
}

#[derive(Serialize)]
struct ListTestsJson {
    schema_version: u32,
    tests: Vec<String>,
}

#[derive(Serialize)]
struct MutationRunJson {
    schema_version: u32,
    ok: bool,
    reports: Vec<MutationReportJson>,
}

#[derive(Serialize)]
struct MutationReportJson {
    test_case: String,
    ok: bool,
    #[serde(flatten)]
    report: MutationReport,
}

/// Parses CLI arguments for `p check`. Returns `Ok(None)` when `-h`/`--help` was requested.
pub fn parse_check_args(args: &[String]) -> Result<Option<CheckCliOptions>, String> {
    let mut opts = CheckCliOptions::default();
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => return Ok(None),
            "--pproj" | "-pp" => {
                let val = args
                    .get(i + 1)
                    .filter(|v| !v.starts_with('-'))
                    .ok_or_else(|| "--pproj requires a path argument".to_string())?;
                opts.compile.pproj = Some(val.clone());
                i += 2;
            }
            "--pfiles" | "-pf" => {
                i += 1;
                let before = opts.compile.pfiles.len();
                while i < args.len() && !args[i].starts_with('-') {
                    opts.compile.pfiles.push(args[i].clone());
                    i += 1;
                }
                if opts.compile.pfiles.len() == before {
                    return Err(
                        "-pf/--pfiles requires at least one file or directory path".to_string()
                    );
                }
            }
            "--list-tests" => {
                opts.list_tests = true;
                i += 1;
            }
            "-tc" | "--testcase" | "--test-case" => {
                let val = args
                    .get(i + 1)
                    .filter(|v| !v.starts_with('-'))
                    .ok_or_else(|| "-tc/--testcase requires a test case name".to_string())?;
                opts.test_case = Some(val.clone());
                i += 2;
            }
            "-s" | "--schedules" | "-i" | "--iterations" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "-s/--schedules requires a positive integer".to_string())?;
                let n: usize = val
                    .parse()
                    .map_err(|_| format!("invalid --schedules value '{val}'"))?;
                if n == 0 {
                    return Err("--schedules must be at least 1".to_string());
                }
                opts.config.schedules = n;
                opts.feedback_pct.schedules = n;
                opts.explicit.auto_handoff_schedules = Some(n);
                i += 2;
            }
            "--max-steps" | "-ms" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "--max-steps requires a positive integer".to_string())?;
                let (steps, fair_steps) = parse_max_steps(val)?;
                opts.config.max_steps = steps;
                opts.config.max_fair_steps = fair_steps;
                opts.feedback_pct.max_steps = steps;
                opts.feedback_pct.max_fair_steps = fair_steps;
                opts.explicit.auto_handoff_max_steps = Some(steps);
                opts.explicit.auto_handoff_max_fair_steps = fair_steps;
                i += 2;
            }
            "--seed" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "--seed requires an unsigned 64-bit integer".to_string())?;
                let seed: u64 = val
                    .parse()
                    .map_err(|_| format!("invalid --seed value '{val}'"))?;
                opts.config.seed = seed;
                opts.feedback_pct.seed = seed;
                opts.explicit.auto_handoff_seed = seed;
                i += 2;
            }
            "-j" | "--jobs" | "--parallel" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "-j/--jobs requires a positive integer".to_string())?;
                let n: usize = val
                    .parse()
                    .map_err(|_| format!("invalid --jobs value '{val}'"))?;
                opts.config.workers = n.max(1);
                opts.explicit.workers = n.max(1);
                i += 2;
            }
            "--strategy" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "--strategy requires a strategy name".to_string())?;
                opts.config.strategy = Strategy::parse(val)?;
                i += 2;
            }
            "--mode" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "--mode requires a mode name".to_string())?;
                let lower = val.to_ascii_lowercase();
                match lower.as_str() {
                    "bugfinding" | "feedbackpct" => {}
                    "pex" | "explicit" | "dfs" => {
                        opts.explicit.mode = ExplicitMode::Dfs;
                    }
                    "bfs" => {
                        opts.explicit.mode = ExplicitMode::Bfs;
                    }
                    "iddfs" => {
                        opts.explicit.mode = ExplicitMode::Iddfs;
                    }
                    "auto" => {
                        opts.explicit.mode = ExplicitMode::Auto;
                    }
                    _ => {
                        return Err(format!(
                            "unsupported --mode '{val}' (supported: bugfinding, pex, bfs, iddfs, auto, feedbackpct)"
                        ));
                    }
                }
                opts.mode = lower;
                i += 2;
            }
            "--bfs" => {
                opts.mode = "bfs".to_string();
                opts.explicit.mode = ExplicitMode::Bfs;
                i += 1;
            }
            "--iddfs" => {
                opts.mode = "iddfs".to_string();
                opts.explicit.mode = ExplicitMode::Iddfs;
                i += 1;
            }
            "--exact-state" => {
                opts.explicit.state_key_mode = StateKeyMode::ExactBytes;
                i += 1;
            }
            "--no-liveness" => {
                opts.explicit.check_liveness = false;
                i += 1;
            }
            "--dpor" => {
                opts.explicit.enable_dpor = true;
                if opts.mode == "bugfinding" {
                    opts.mode = "pex".to_string();
                    opts.explicit.mode = ExplicitMode::Dfs;
                }
                i += 1;
            }
            "--symmetry" => {
                opts.explicit.enable_symmetry = true;
                if opts.mode == "bugfinding" {
                    opts.mode = "pex".to_string();
                    opts.explicit.mode = ExplicitMode::Dfs;
                }
                i += 1;
            }
            "--scalarset" => {
                opts.explicit.enable_scalarset = true;
                if opts.mode == "bugfinding" {
                    opts.mode = "pex".to_string();
                    opts.explicit.mode = ExplicitMode::Dfs;
                }
                i += 1;
            }
            "--transport" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "--transport requires fifo|bag".to_string())?;
                let transport = match val.to_ascii_lowercase().as_str() {
                    "fifo" | "receiver-fifo" => p_checker::TransportMode::ReceiverFifo,
                    "bag" | "unordered-bag" => p_checker::TransportMode::UnorderedBag,
                    other => {
                        return Err(format!(
                            "unsupported --transport '{other}' (supported: fifo, bag)"
                        ));
                    }
                };
                opts.config.transport = transport;
                opts.explicit.transport_mode = transport;
                opts.feedback_pct.transport = transport;
                i += 2;
            }
            "--expect-bug" => {
                opts.explicit.expect_bug = true;
                i += 1;
            }
            "--max-states" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "--max-states requires a positive integer".to_string())?;
                let n: usize = val
                    .parse()
                    .map_err(|_| format!("invalid --max-states value '{val}'"))?;
                opts.explicit.max_states = n.max(1);
                i += 2;
            }
            "--max-depth" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "--max-depth requires a positive integer".to_string())?;
                let n: usize = val
                    .parse()
                    .map_err(|_| format!("invalid --max-depth value '{val}'"))?;
                opts.explicit.max_depth = n.max(1);
                i += 2;
            }
            "--sch-feedbackpct" => {
                opts.mode = "feedbackpct".to_string();
                if let Some(next) = args.get(i + 1)
                    && let Ok(d) = next.parse::<usize>()
                {
                    opts.feedback_pct.priority_switch_points = d;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            "--timeline" => {
                let val = args.get(i + 1).ok_or_else(|| {
                    "--timeline requires pairwise|kgram[:k]|causal|hybrid".to_string()
                })?;
                opts.feedback_pct.timeline_repr = parse_timeline_repr(val)?;
                i += 2;
            }
            "--mutation" => {
                opts.mutation = true;
                i += 1;
            }
            "--timeout" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "--timeout requires a duration in seconds".to_string())?;
                let secs: f64 = val
                    .parse()
                    .map_err(|_| format!("invalid --timeout value '{val}'"))?;
                const MAX_TIMEOUT_SECS: f64 = 86_400.0 * 365.0;
                if !secs.is_finite() || secs < 0.0 || secs > MAX_TIMEOUT_SECS {
                    return Err(format!(
                        "--timeout must be a finite duration between 0 and {MAX_TIMEOUT_SECS} seconds"
                    ));
                }
                let ms = (secs * 1000.0).round() as u64;
                opts.config.timeout_ms = Some(ms);
                opts.explicit.timeout_ms = Some(ms);
                i += 2;
            }
            "--max-queue-size" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "--max-queue-size requires a positive integer".to_string())?;
                let n: usize = val
                    .parse()
                    .map_err(|_| format!("invalid --max-queue-size value '{val}'"))?;
                opts.config.max_queue_size = Some(n);
                opts.explicit.max_queue_size = Some(n);
                opts.feedback_pct.max_queue_size = Some(n);
                i += 2;
            }
            "--liveness-threshold" => {
                let val = args.get(i + 1).ok_or_else(|| {
                    "--liveness-threshold requires a positive integer".to_string()
                })?;
                let n: usize = val
                    .parse()
                    .map_err(|_| format!("invalid --liveness-threshold value '{val}'"))?;
                opts.config.liveness_temperature_threshold = Some(n.max(1));
                i += 2;
            }
            "--json" => {
                opts.json = true;
                i += 1;
            }
            "--ndjson" => {
                opts.ndjson = true;
                i += 1;
            }
            "--mermaid" => {
                opts.mermaid = true;
                i += 1;
            }
            "--legacy-output" => {
                opts.legacy_output = true;
                i += 1;
            }
            "-o" | "--outdir" | "--out-dir" => {
                let val = args
                    .get(i + 1)
                    .filter(|v| !v.starts_with('-'))
                    .ok_or_else(|| "-o/--outdir requires a directory path".to_string())?;
                opts.out_dir = Some(val.clone());
                i += 2;
            }
            "--strict-lints" => {
                opts.config.fail_on_blocking_lints = true;
                opts.explicit.fail_on_blocking_lints = true;
                i += 1;
            }
            "--no-shrink" => {
                opts.config.shrink_bug_trace = false;
                opts.explicit.shrink_bug_trace = false;
                i += 1;
            }
            "--ignore-foreign-files" => {
                opts.compile.ignore_foreign_files = true;
                i += 1;
            }
            other if other.ends_with(".pproj") => {
                opts.compile.pproj = Some(other.to_string());
                i += 1;
            }
            other if other.ends_with(".p") => {
                opts.compile.pfiles.push(other.to_string());
                i += 1;
            }
            other => {
                return Err(format!("unrecognized option '{other}'"));
            }
        }
    }

    if opts.json && opts.ndjson {
        return Err("--json and --ndjson are mutually exclusive".to_string());
    }

    Ok(Some(opts))
}

/// Parses `N` or `N,M`: the step bounds of unfair and of fair schedules.
fn parse_max_steps(val: &str) -> Result<(usize, Option<usize>), String> {
    let number = |text: &str| -> Result<usize, String> {
        match text.trim().parse::<usize>() {
            Ok(0) => Err("--max-steps must be at least 1".to_string()),
            Ok(n) => Ok(n),
            Err(_) => Err(format!("invalid --max-steps value '{val}'")),
        }
    };
    let Some((unfair, fair)) = val.split_once(',') else {
        return Ok((number(val)?, None));
    };
    let (unfair, fair) = (number(unfair)?, number(fair)?);
    if fair < unfair {
        return Err(format!(
            "invalid --max-steps value '{val}': fair schedules need at least as many steps as unfair ones"
        ));
    }
    Ok((unfair, Some(fair)))
}

fn parse_timeline_repr(raw: &str) -> Result<TimelineRepr, String> {
    let lower = raw.to_ascii_lowercase();
    if lower == "pairwise" {
        return Ok(TimelineRepr::Pairwise);
    }
    if lower == "causal" {
        return Ok(TimelineRepr::Causal);
    }
    if lower == "hybrid" {
        return Ok(TimelineRepr::Hybrid);
    }
    if lower == "kgram" {
        return Ok(TimelineRepr::KGram { k: 3 });
    }
    if let Some(k_str) = lower.strip_prefix("kgram:") {
        let k: usize = k_str
            .parse()
            .map_err(|_| format!("invalid kgram value '{raw}'"))?;
        return Ok(TimelineRepr::KGram { k: k.max(1) });
    }
    Err(format!(
        "unsupported --timeline '{raw}' (supported: pairwise, kgram[:k], causal, hybrid)"
    ))
}

const CHECK_HELP: &str = "\
Usage: p check [OPTIONS] [PROJECT.pproj | FILE.p...]

Options:
  --pproj, -pp <path>            Path to .pproj project file
  --pfiles, -pf <files...>       Explicit list of .p source files
  --list-tests                   List all compiled test cases and exit
  -tc, --testcase <name>         Test case to check (default: all); the name of a parametric test selects all its variants
  -s, --schedules, -i <N>        Number of schedules to explore (default: 100)
  --max-steps, -ms <N[,M]>       Maximum steps per schedule: N for unfair strategies, M for fair ones
                                 (default: 10000,100000; M defaults to 10*N)
  --seed <u64>                   Deterministic base seed (default: 0)
  -j, --jobs, --parallel <N>     Number of parallel worker threads (default: 1)
  --strategy <name>              random | pct[:d] | fairpct[:d] | pos | probabilistic[:p] | replay[:seed[@depth][:inner]]
                                 pct and pos are unfair: they judge liveness only where a run ends
  --mode <name>                  bugfinding | pex | bfs | iddfs | auto | feedbackpct
  --bfs / --iddfs                Shortcut for explicit BFS or IDDFS mode
  --exact-state                  Use exact canonical Box<[u8]> state keys in PEx mode
  --no-liveness                  In PEx, do not look for cycles in which a spec stays hot (enables Source-Set DPOR & parallel DFS);
                                 a spec that is hot when a run ends is still reported
  --dpor / --symmetry            Enable Receiver-FIFO Actor DPOR / choose(n) symmetry in PEx
  --scalarset                    Enable opt-in scalarset machine-ID symmetry reduction in PEx
  --transport <fifo|bag>         How buffers deliver messages, in every mode: oldest first (default), or any message
                                 (bag: --dpor has no effect and PEx has no cycle check for liveness)
  --max-states <N>               State cap for PEx/Auto modes (default: 250000)
  --max-depth <N>                Depth cap for PEx/Auto modes (default: 500)
  --expect-bug                   Succeed only if a bug is found
  --sch-feedbackpct [d]          Run Fest feedback-guided PCT scenario coverage
  --timeline <repr>              pairwise | kgram[:k] | causal | hybrid (default: hybrid)
  --mutation                     Run bytecode mutation testing on the selected plan
  --timeout <secs>               Maximum checking duration in seconds
  --max-queue-size <N>           Bound per-machine inbox queue length; runs that need more are cut (incomplete)
  --liveness-threshold <N>       In fair schedules, report a spec hot for more than N steps since it was last cold
                                 (default: half the fair step bound)
  --json                         Print one JSON document with the reports of all selected tests
  --ndjson                       Stream NDJSON progress lines, and a result line for each test
  --mermaid                      Print a Mermaid sequenceDiagram of the counterexample; with several tests, a Markdown
                                 document with one diagram for each
  --legacy-output                Write legacy <tc>_0_0.txt, .trace.json, and .coverage.txt
  -o, --outdir <dir>             Output directory for legacy/scenario coverage artifacts
  --strict-lints                 Fail when blocking static lints (L0100+) are present
  --no-shrink                    Disable post-bug counterexample trace shrinking
  --ignore-foreign-files         Ignore non-P foreign files listed in .pproj
  -h, --help                     Show this help text

Exit codes:
  0  pass (with --expect-bug: a bug was found)
  1  bug found, expected bug not found, or compile error
  2  command-line usage error
  3  no bug, but no pass either: the check stopped at a limit (INCOMPLETE), every run was
     discarded by a false `assume`, or the model declares no test (NOTHING CHECKED)

`p check` does not evaluate `invariant`, `init-condition` and `axiom`, and says so if the model has
any. `p verify` uses them.

A model without a `test` is checked only if it has a machine `Main` without a parameter. That
check starts with this machine, includes every machine and spec, and is called `Default`.

Foreign Rust options:
  --allow-foreign                Opt-in to compiling and executing external Rust .rs foreign modules
  --foreign-rs <FILE.rs...>      Rust foreign implementation files (requires --allow-foreign)
  --foreign-cache-dir <dir>      Override isolated XDG foreign build cache directory
";

/// Runs `p check` purely over `host`, returning exit code `0` (pass), `1` (bug/compile error),
/// `2` (CLI usage error) or `3` (no bug, but the check did not finish or checked nothing; see
/// `EXIT_INCONCLUSIVE`).
pub fn run_check_cmd(args: &[String], host: &mut dyn Host) -> i32 {
    let opts = match parse_check_args(args) {
        Ok(Some(o)) => o,
        Ok(None) => {
            host.write_stdout(CHECK_HELP);
            return 0;
        }
        Err(msg) => {
            host.write_stderr(&format!("error: {msg}\n"));
            return 2;
        }
    };

    // 1. Compile P project -> Core P IR.
    let compiled = compile(host, &opts.compile);
    if !compiled.ok || compiled.core_ir.is_none() {
        emit_compile_failure(host, &opts, &compiled.source_map, &compiled.diagnostics);
        return 1;
    }
    let core = compiled.core_ir.as_ref().unwrap();

    // 2. Compile Core P IR -> immutable bytecode `Arc<Code>`.
    let code = match compile_program(core) {
        Ok(c) => c,
        Err(diags) => {
            emit_compile_failure(host, &opts, &compiled.source_map, &diags);
            return 1;
        }
    };

    // 3. Handle `--list-tests`.
    if opts.list_tests {
        let names: Vec<String> = runnable_plans(&code)
            .map(|(_, p)| p.name.to_string())
            .collect();
        if opts.json {
            let payload = ListTestsJson {
                schema_version: CHECK_SCHEMA_VERSION,
                tests: names,
            };
            let json =
                serde_json::to_string_pretty(&payload).expect("ListTestsJson serialization failed");
            host.write_stdout(&format!("{json}\n"));
        } else {
            for name in names {
                host.write_stdout(&format!("{name}\n"));
            }
        }
        return 0;
    }

    // 4. Select plan(s) to check.
    let selected_indices = match select_plans(&code, opts.test_case.as_deref()) {
        Ok(indices) => indices,
        Err(msg) => {
            if opts.json || opts.ndjson {
                let report = CheckReport::not_run(
                    opts.test_case.clone().unwrap_or_default(),
                    opts.mode.clone(),
                    vec![p_diag::Diagnostic::bare_error(msg.clone()).to_json(&compiled.source_map)],
                );
                if opts.ndjson {
                    host.write_stdout(&format!("{}\n", render_ndjson_final(&report)));
                } else {
                    host.write_stdout(&format!("{}\n", render_check_json(vec![report])));
                }
            } else {
                host.write_stderr(&format!("error: {msg}\n"));
            }
            return 1;
        }
    };

    if selected_indices.is_empty() {
        let mut report = CheckReport::no_tests(opts.mode.clone());
        report.not_evaluated = NotEvaluated::of(core);
        emit_report(host, &opts, &report, None, false);
        let exit_code = exit_code_for([&report]);
        if opts.json {
            host.write_stdout(&format!("{}\n", render_check_json(vec![report])));
        }
        return exit_code;
    }

    // 5. Run selected verification engine on each selected plan.
    let registry = Arc::new(ForeignRegistry::new());
    let several = selected_indices.len() > 1;
    let mut mutation_reports: Vec<MutationReportJson> = Vec::new();
    let mut reports: Vec<CheckReport> = Vec::new();

    for plan_idx in selected_indices {
        if opts.mutation {
            let mut mcfg = opts.explicit.clone();
            if opts.mode == "bugfinding" {
                mcfg.mode = ExplicitMode::Auto;
            }
            let report: MutationReport = run_mutation_check(
                core,
                Arc::clone(&code),
                plan_idx,
                Arc::clone(&registry),
                &mcfg,
                None,
            );
            let test_case = code.plans[plan_idx].name.to_string();
            if !opts.json {
                host.write_stdout(&format!(
                    "Mutation testing ({test_case}): {}/{} killed ({:.1}%), {} survived\n",
                    report.killed, report.total_mutants, report.mutation_score_pct, report.survived,
                ));
            }
            mutation_reports.push(MutationReportJson {
                test_case,
                ok: report.survived == 0,
                report,
            });
            continue;
        }

        if opts.mode == "feedbackpct" {
            let lint_out = p_checker::quality::lint::run_lints(core, Some(&compiled.source_map));
            if opts.config.fail_on_blocking_lints && lint_out.has_blocking {
                let tc_name = code
                    .plans
                    .get(plan_idx)
                    .map(|p| p.name.to_string())
                    .unwrap_or_else(|| format!("plan_{plan_idx}"));
                let mut report =
                    CheckReport::not_run(tc_name, "feedbackpct", lint_out.json_diagnostics);
                report.not_evaluated = NotEvaluated::of(core);
                emit_report(host, &opts, &report, None, several);
                reports.push(report);
                continue;
            }

            let fb = FeedbackPctEngine::run_with_context(
                Arc::clone(&code),
                plan_idx,
                Arc::clone(&registry),
                Some(&compiled.source_map),
                &opts.feedback_pct,
            );
            if let Some(out_dir) = &opts.out_dir {
                let safe_tc = sanitize_filename(&fb.scenario_report.test_case);
                let path = format!("{out_dir}/{safe_tc}_scenario_coverage.json");
                let scen_json = serde_json::to_string_pretty(&fb.scenario_report)
                    .unwrap_or_else(|_| "{}".to_string());
                if let Err(e) = host.write_file(&path, &scen_json) {
                    host.write_stderr(&format!("error: failed to write '{path}': {e}\n"));
                    return 1;
                }
            }
            let mut report = match fb.to_check_report() {
                Ok(r) => r,
                Err(e) => {
                    host.write_stderr(&format!("error: failed to build check report: {e}\n"));
                    return 1;
                }
            };
            report.lints = lint_out.json_diagnostics;
            report.not_evaluated = NotEvaluated::of(core);
            report.apply_expect_bug(opts.explicit.expect_bug);
            emit_report(host, &opts, &report, fb.first_bug_trace.as_ref(), several);
            if !(opts.ndjson || opts.json || opts.mermaid) {
                host.write_stdout(&format!(
                    "Fest scenario coverage: {} scenario(s), {} distinct timeline(s)\n",
                    fb.scenario_report.scenarios.len(),
                    fb.distinct_timelines
                ));
            }
            reports.push(report);
            continue;
        }

        let mut outcome: CheckOutcome = match opts.mode.as_str() {
            "pex" | "explicit" | "dfs" | "bfs" | "iddfs" | "auto" => run_explicit_plan(
                core,
                Arc::clone(&code),
                plan_idx,
                Arc::clone(&registry),
                Some(&compiled.source_map),
                &opts,
            ),
            _ => {
                let mut bf_out = if opts.ndjson {
                    let mut progress_cb = |ev: ProgressEvent| {
                        host.write_stdout(&format!("{}\n", render_ndjson_progress(&ev)));
                    };
                    BugFindingEngine::check_with_context(
                        Arc::clone(&code),
                        plan_idx,
                        Arc::clone(&registry),
                        Some(core),
                        Some(&compiled.source_map),
                        &opts.config,
                        Some(&mut progress_cb),
                    )
                } else {
                    BugFindingEngine::check_with_context(
                        Arc::clone(&code),
                        plan_idx,
                        Arc::clone(&registry),
                        Some(core),
                        Some(&compiled.source_map),
                        &opts.config,
                        None,
                    )
                };
                bf_out.report.apply_expect_bug(opts.explicit.expect_bug);
                bf_out
            }
        };

        outcome.report.not_evaluated = NotEvaluated::of(core);

        // 6. Optional `--legacy-output` artifact emission via `host.write_file`.
        if opts.legacy_output {
            let out_dir = opts
                .out_dir
                .as_deref()
                .unwrap_or("PCheckerOutput/BugFinding");
            let safe_tc = sanitize_filename(&outcome.report.test_case);
            let txt_path = format!("{out_dir}/{safe_tc}_0_0.txt");
            let trace_json_path = format!("{out_dir}/{safe_tc}_0_0.trace.json");
            let cov_path = format!("{out_dir}/{safe_tc}.coverage.txt");

            if let Some(ref mut bug) = outcome.report.bug {
                bug.full_trace_path = Some(trace_json_path.clone());
            }

            let legacy = render_legacy_outputs_with_strategy(
                &outcome.report,
                outcome.trace.as_ref(),
                Some(&outcome.strategy_name),
            );
            if let Err(e) = host.write_file(&txt_path, &legacy.txt) {
                host.write_stderr(&format!("error: failed to write '{txt_path}': {e}\n"));
                return 1;
            }
            if let Err(e) = host.write_file(&trace_json_path, &legacy.trace_json) {
                host.write_stderr(&format!(
                    "error: failed to write '{trace_json_path}': {e}\n"
                ));
                return 1;
            }
            if let Err(e) = host.write_file(&cov_path, &legacy.coverage_txt) {
                host.write_stderr(&format!("error: failed to write '{cov_path}': {e}\n"));
                return 1;
            }
        }

        // 7. Render selected primary view to stdout.
        emit_report(
            host,
            &opts,
            &outcome.report,
            outcome.trace.as_ref(),
            several,
        );

        reports.push(outcome.report);
    }

    if opts.mutation {
        let ok = mutation_reports.iter().all(|r| r.ok);
        if opts.json {
            let payload = MutationRunJson {
                schema_version: CHECK_SCHEMA_VERSION,
                ok,
                reports: mutation_reports,
            };
            let json = serde_json::to_string_pretty(&payload)
                .expect("MutationRunJson serialization failed");
            host.write_stdout(&format!("{json}\n"));
        }
        return i32::from(!ok);
    }

    let exit_code = exit_code_for(&reports);
    if opts.json {
        host.write_stdout(&format!("{}\n", render_check_json(reports)));
    }
    exit_code
}

/// Prints the report of one test in the selected view. `--json` prints nothing here: its single
/// document needs all reports, so it is written once every test has run.
fn emit_report(
    host: &mut dyn Host,
    opts: &CheckCliOptions,
    report: &CheckReport,
    trace: Option<&ExecutionTrace>,
    several: bool,
) {
    if opts.json {
        return;
    }
    if opts.ndjson {
        host.write_stdout(&format!("{}\n", render_ndjson_final(report)));
    } else if opts.mermaid {
        let diagram = match trace {
            Some(trace) => render_mermaid_sequence(trace),
            None => format!(
                "sequenceDiagram\n    participant System as System\n    Note over System: {}\n",
                mermaid_note(report)
            ),
        };
        if several {
            // A Mermaid file holds one diagram, but a Markdown file can have many.
            let title = &report.test_case;
            host.write_stdout(&format!("## {title}\n\n```mermaid\n{diagram}```\n\n"));
        } else {
            host.write_stdout(&diagram);
        }
    } else {
        host.write_stdout(&render_check_text(report, trace));
    }
}

fn run_explicit_plan(
    core: &p_ir::CoreProgram,
    code: Arc<p_vm::code::Code>,
    plan_idx: usize,
    registry: Arc<ForeignRegistry>,
    sm: Option<&SourceMap>,
    opts: &CheckCliOptions,
) -> CheckOutcome {
    let cfg = &opts.explicit;
    let has_queue_bound = cfg.max_queue_size.is_some();
    if cfg.transport_mode == p_checker::TransportMode::UnorderedBag {
        // The search over bags applies its own reductions: `cfg.enable_symmetry`, but not DPOR.
        return ExplicitEngine::run_with_context(core, code, plan_idx, registry, sm, cfg).check;
    }
    let exp = match (cfg.mode, cfg.enable_dpor, cfg.enable_symmetry) {
        (ExplicitMode::Auto, true, true) => {
            let mut red = CompositeReduction::new(
                ActorDporReduction::for_plan(Arc::clone(&code), plan_idx)
                    .with_queue_bound(has_queue_bound),
                ChooseSymmetryReduction::for_plan(Arc::clone(&code), plan_idx),
            );
            run_auto_with_reduction_and_context(core, code, plan_idx, registry, sm, cfg, &mut red)
        }
        (ExplicitMode::Auto, true, false) => {
            let mut red = ActorDporReduction::for_plan(Arc::clone(&code), plan_idx)
                .with_queue_bound(has_queue_bound);
            run_auto_with_reduction_and_context(core, code, plan_idx, registry, sm, cfg, &mut red)
        }
        (ExplicitMode::Auto, false, true) => {
            let mut red = ChooseSymmetryReduction::for_plan(Arc::clone(&code), plan_idx);
            run_auto_with_reduction_and_context(core, code, plan_idx, registry, sm, cfg, &mut red)
        }
        (ExplicitMode::Auto, false, false) => {
            ExplicitEngine::run_with_context(core, code, plan_idx, registry, sm, cfg)
        }
        (ExplicitMode::Dfs, true, false) if !cfg.check_liveness => {
            run_source_set_dpor_with_context(core, code, plan_idx, registry, sm, cfg)
        }
        (_, true, true) => {
            let mut red = CompositeReduction::new(
                ActorDporReduction::for_plan(Arc::clone(&code), plan_idx)
                    .with_queue_bound(has_queue_bound),
                ChooseSymmetryReduction::for_plan(Arc::clone(&code), plan_idx),
            );
            ExplicitEngine::run_with_reduction_and_context(
                core, code, plan_idx, registry, sm, cfg, &mut red,
            )
        }
        (_, true, false) => {
            let mut red = ActorDporReduction::for_plan(Arc::clone(&code), plan_idx)
                .with_queue_bound(has_queue_bound);
            ExplicitEngine::run_with_reduction_and_context(
                core, code, plan_idx, registry, sm, cfg, &mut red,
            )
        }
        (_, false, true) => {
            let mut red = ChooseSymmetryReduction::for_plan(Arc::clone(&code), plan_idx);
            ExplicitEngine::run_with_reduction_and_context(
                core, code, plan_idx, registry, sm, cfg, &mut red,
            )
        }
        (_, false, false) => {
            ExplicitEngine::run_with_context(core, code, plan_idx, registry, sm, cfg)
        }
    };
    exp.check
}

/// The plans that can be run. A model without tests has a plan that starts nothing, unless it has a
/// machine `Main`.
fn runnable_plans(code: &p_vm::code::Code) -> impl Iterator<Item = (usize, &p_vm::code::CodePlan)> {
    let plans = code.plans.iter().enumerate();
    plans.filter(|(_, p)| p.main.is_some())
}

/// The plans to check: all, or those that `requested` names. A parametric test has one plan for
/// each variant, and its name selects all of them. Without `requested`, the result is empty if the
/// model has no test; see [`CheckReport::no_tests`].
pub fn select_plans(
    code: &p_vm::code::Code,
    requested: Option<&str>,
) -> Result<Vec<usize>, String> {
    let Some(name) = requested else {
        return Ok(runnable_plans(code).map(|(idx, _)| idx).collect());
    };
    if let Some((idx, _)) = runnable_plans(code).find(|(_, p)| p.name == name) {
        return Ok(vec![idx]);
    }
    let variants: Vec<usize> = runnable_plans(code)
        .filter(|(_, p)| p.base_test.as_deref() == Some(name))
        .map(|(idx, _)| idx)
        .collect();
    if variants.is_empty() {
        let available: Vec<&str> = runnable_plans(code).map(|(_, p)| p.name.as_str()).collect();
        if available.is_empty() {
            return Err(format!(
                "test case '{name}' not found: the model declares no test"
            ));
        }
        return Err(format!(
            "test case '{name}' not found (available: {})",
            available.join(", ")
        ));
    }
    Ok(variants)
}

fn emit_compile_failure(
    host: &mut dyn Host,
    opts: &CheckCliOptions,
    sm: &p_span::SourceMap,
    diagnostics: &[p_diag::Diagnostic],
) {
    if opts.json || opts.ndjson {
        let json_diags = diagnostics.iter().map(|d| d.to_json(sm)).collect();
        let report = CheckReport::not_run(
            opts.test_case.clone().unwrap_or_default(),
            opts.mode.clone(),
            json_diags,
        );
        if opts.ndjson {
            host.write_stdout(&format!("{}\n", render_ndjson_final(&report)));
        } else {
            host.write_stdout(&format!("{}\n", render_check_json(vec![report])));
        }
    } else {
        for d in diagnostics {
            if d.severity == Severity::Error || d.severity == Severity::Warning {
                host.write_stderr(&d.render_pretty(sm));
            }
        }
    }
}

/// What `--mermaid` shows when there is no trace to draw.
fn mermaid_note(report: &CheckReport) -> String {
    let result = match report.verdict {
        Verdict::Pass => "passed",
        Verdict::Incomplete => "did not finish",
        Verdict::AllRunsDiscarded | Verdict::NoTests => "checked nothing",
        Verdict::Bug | Verdict::ExpectedBugNotFound | Verdict::NotRun => "failed",
    };
    let covered = match report.exploration.states {
        Some(n) => format!("{n} states"),
        None => format!("{} schedules", report.schedules_explored),
    };
    format!(
        "{} {result} ({covered}, {} bugs)",
        sanitize_mermaid_label(&report.test_case),
        report.bugs_found
    )
}

fn sanitize_filename(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        "test".to_string()
    } else {
        out
    }
}
