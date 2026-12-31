//! Pure `p check` command driver wired over [`Host`], `p-vm`, `p-checker`, and the 4 pure report views.

use std::sync::Arc;

use p_checker::explicit::auto::{MutationReport, run_mutation_check};
use p_checker::explicit::engine::ExplicitEngine;
use p_checker::fest::steering::{FeedbackPctConfig, FeedbackPctEngine};
use p_checker::properties::combine_tests;
use p_checker::{
    BufferKind, BugFindingEngine, CHECK_SCHEMA_VERSION, CheckConfig, CheckOutcome, CheckReport,
    ExecutionTrace, ExplicitConfig, ExplicitMode, NotEvaluated, ProgressEvent,
    ReductionWithoutEffect, StateKeyMode, Strategy, TimelineRepr, Verdict, exit_code_for,
};
use p_diag::Severity;
use p_project::find_workspace;
use p_vm::ForeignRegistry;
use p_vm::compile::compile_program;
use serde::Serialize;

use crate::compile::{CompileOptions, compile};
use crate::host::{Host, HostProjectFs};
use crate::project::{ProjectSettings, Refused, settings};
use crate::report::{
    render_check_json, render_check_text, render_legacy_outputs_with_strategy,
    render_mermaid_sequence, render_ndjson_final, render_ndjson_progress, sanitize_mermaid_label,
};

/// Parsed CLI options for `p check`.
#[derive(Debug, Clone)]
pub struct CheckCliOptions {
    pub compile: CompileOptions,
    /// The table `[check.name]` of the project's `p.toml` to use.
    pub profile: Option<String>,
    /// All projects that a `p.toml` lists.
    pub all: bool,
    /// The name of the project, if it has a `p.toml`. No option sets it.
    pub project: Option<String>,
    /// See [`CheckReport::replay_options`].
    pub replay_options: String,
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
            profile: None,
            all: false,
            project: None,
            replay_options: String::new(),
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

const MODES: [&str; 8] = [
    "bugfinding",
    "pex",
    "explicit",
    "dfs",
    "bfs",
    "iddfs",
    "auto",
    "feedbackpct",
];

/// The options that are on or off. `--no-name` switches one off that the `p.toml` switches on, or
/// that is on without being asked for.
const SWITCHES: [&str; 8] = [
    "dpor",
    "exact-state",
    "invariants",
    "liveness",
    "scalarset",
    "shrink",
    "strict-lints",
    "symmetry",
];

/// Those that make an exhaustive search smaller.
const REDUCTIONS: [&str; 3] = ["dpor", "symmetry", "scalarset"];

/// `--name` or `--no-name` for one of [`SWITCHES`].
fn switch(arg: &str) -> Option<(&str, bool)> {
    let name = arg.strip_prefix("--")?;
    let (name, on) = match name.strip_prefix("no-") {
        Some(name) => (name, false),
        None => (name, true),
    };
    SWITCHES.contains(&name).then_some((name, on))
}

impl CheckCliOptions {
    fn set_switch(&mut self, name: &str, on: bool) {
        match name {
            "dpor" => self.explicit.enable_dpor = on,
            "exact-state" => {
                self.explicit.state_key_mode = match on {
                    true => StateKeyMode::ExactBytes,
                    false => ExplicitConfig::default().state_key_mode,
                }
            }
            "invariants" => {
                self.config.invariants = on;
                self.explicit.invariants = on;
            }
            "liveness" => self.explicit.check_liveness = on,
            "scalarset" => self.explicit.enable_scalarset = on,
            "shrink" => {
                self.config.shrink_bug_trace = on;
                self.explicit.shrink_bug_trace = on;
            }
            "strict-lints" => {
                self.config.fail_on_blocking_lints = on;
                self.explicit.fail_on_blocking_lints = on;
            }
            "symmetry" => self.explicit.enable_symmetry = on,
            _ => unreachable!("all names in SWITCHES are here"),
        }
    }
}

/// Parses CLI arguments for `p check`. Returns `Ok(None)` when `-h`/`--help` was requested.
pub fn parse_check_args(args: &[String]) -> Result<Option<CheckCliOptions>, String> {
    let mut opts = CheckCliOptions::default();
    // Without one, a reduction of the exhaustive search asks for that search.
    let mut mode: Option<String> = None;
    let mut i = 0usize;
    while i < args.len() {
        if let Some((name, on)) = switch(&args[i]) {
            opts.set_switch(name, on);
            if on && REDUCTIONS.contains(&name) && mode.as_deref() == Some("bugfinding") {
                mode = None;
            }
            i += 1;
            continue;
        }
        match args[i].as_str() {
            "-h" | "--help" => return Ok(None),
            "--profile" => {
                let val = args
                    .get(i + 1)
                    .filter(|v| !v.starts_with('-'))
                    .ok_or_else(|| "--profile requires a name".to_string())?;
                opts.profile = Some(val.clone());
                i += 2;
            }
            "--all" => {
                opts.all = true;
                i += 1;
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
                if !MODES.contains(&lower.as_str()) {
                    return Err(format!(
                        "unsupported --mode '{val}' (supported: bugfinding, pex, bfs, iddfs, auto, feedbackpct)"
                    ));
                }
                mode = Some(lower);
                i += 2;
            }
            "--bfs" | "--iddfs" => {
                mode = Some(args[i][2..].to_string());
                i += 1;
            }
            "--default-buffer" => {
                let val = args.get(i + 1).map_or("", String::as_str);
                let kind = BufferKind::from_name(val).ok_or_else(|| {
                    "--default-buffer requires queue, perSender or bag".to_string()
                })?;
                opts.config.default_buffer = kind;
                opts.explicit.default_buffer = kind;
                opts.feedback_pct.default_buffer = kind;
                i += 2;
            }
            "--transport" => {
                return Err(
                    "--transport is now --default-buffer: use `--default-buffer queue` for `fifo`, \
                     and `--default-buffer bag` for `bag`. A machine can also declare its buffer: \
                     `machine M [buffer = bag] { ... }`"
                        .to_string(),
                );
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
                mode = Some("feedbackpct".to_string());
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
            "--ignore-foreign-files" => {
                opts.compile.ignore_foreign_files = true;
                i += 1;
            }
            other => {
                if !opts.compile.take_project_arg(args, &mut i)? {
                    return Err(format!("unrecognized option '{other}'"));
                }
            }
        }
    }
    let reduces = &opts.explicit;
    let reduces = reduces.enable_dpor || reduces.enable_symmetry || reduces.enable_scalarset;
    opts.mode = match mode {
        // It runs one schedule again, whatever found it.
        _ if matches!(opts.config.strategy, Strategy::Replay { .. }) => "bugfinding".to_string(),
        Some(mode) => mode,
        None if reduces => "pex".to_string(),
        None => "bugfinding".to_string(),
    };
    opts.explicit.mode = match opts.mode.as_str() {
        "bfs" => ExplicitMode::Bfs,
        "iddfs" => ExplicitMode::Iddfs,
        "auto" => ExplicitMode::Auto,
        _ => ExplicitMode::Dfs,
    };

    if opts.json && opts.ndjson {
        return Err("--json and --ndjson are mutually exclusive".to_string());
    }
    if opts.config.invariants && opts.mode == "feedbackpct" {
        return Err(
            "--invariants does not work with --mode feedbackpct; use bugfinding, pex, bfs, iddfs \
             or auto"
                .to_string(),
        );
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
Usage: p check [OPTIONS] [PROJECT | FILE.p...]

PROJECT is a folder with a p.toml, or a .pproj file. Without one, p looks for a p.toml in the current
folder and then in the folders above it. The tables `[check]` and `[check.<name>]` of a p.toml set the
options that have a long name, such as `max-steps = 500` or `invariants = true`; an option of the
command line wins.

Options:
  --project, --pproj, -pp <path> The project
  --pfiles, -pf <files...>       Single .p files, or folders with such files
  --profile <name>               Use the settings in `[check.<name>]`, too
  --all                          Check all projects that the table `[workspace]` of a p.toml lists
  --list-tests                   List all compiled test cases and exit
  -tc, --testcase <name>         Test case to check (default: all); the name of a parametric test selects all its variants
  -s, --schedules, -i <N>        Number of schedules to explore (default: 100)
  --max-steps, -ms <N[,M]>       Maximum steps per schedule: N for unfair strategies, M for fair ones
                                 (default: 10000,100000; M defaults to 10*N)
  --seed <u64>                   Deterministic base seed (default: 0)
  -j, --jobs, --parallel <N>     Number of parallel worker threads (default: 1)
  --strategy <name>              mixed | random | pct[:d] | fairpct[:d] | pos | probabilistic[:p] | replay[:seed[@depth][:inner]]
                                 (default: mixed, which takes random, pos and pct:3 in turn)
                                 pct and pos are unfair: they judge liveness only where a run ends
  --mode <name>                  bugfinding | pex | bfs | iddfs | auto | feedbackpct
  --bfs / --iddfs                Shortcut for explicit BFS or IDDFS mode
  --exact-state                  Use exact canonical Box<[u8]> state keys in PEx mode
  --no-liveness                  In PEx, do not look for cycles in which a spec stays hot (enables Source-Set DPOR & parallel DFS);
                                 a spec that is hot when a run ends is still reported
  --dpor / --symmetry            Enable Receiver-FIFO Actor DPOR / choose(n) symmetry in PEx
  --scalarset                    Enable opt-in scalarset machine-ID symmetry reduction in PEx
                                 (the report says if a reduction that you ask for had no effect, and why)
  --default-buffer <kind>        The buffer of machines that do not declare one with `[buffer = ...]`: queue (oldest message
                                 first, the default), perSender (oldest of any one sender) or bag (any message).
                                 --dpor works only if every machine has a queue
  --max-states <N>               State cap for PEx/Auto modes (default: 250000)
  --max-depth <N>                Depth cap for PEx/Auto modes (default: 500)
  --expect-bug                   Succeed only if a bug is found
  --sch-feedbackpct [d]          Run Fest feedback-guided PCT scenario coverage
  --timeline <repr>              pairwise | kgram[:k] | causal | hybrid (default: hybrid)
  --invariants                   Also evaluate each `invariant` in every state in which no handler is running, look for
                                 such a state that satisfies each `reachable`, and evaluate each `init-condition` and
                                 `axiom` when the main machine has created the system; the report says how often, and
                                 names those that cannot be checked (switches --dpor off).
                                 A `reachable` or `expect violation` inside a test needs no option
  --mutation                     Run bytecode mutation testing on the selected tests, without those that have an
                                 `expect violation`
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
  --no-<name>                    Switch off --invariants, --dpor, --symmetry, --scalarset, --exact-state or --strict-lints
                                 of the p.toml
  --ignore-foreign-files         Ignore non-P foreign files listed in .pproj
  -h, --help                     Show this help text

Exit codes:
  0  pass (with --expect-bug: a bug was found; for a test with `expect violation X;`: X failed)
  1  bug found, expected bug or violation not found, compile error, or no test that ran got to a
     state that satisfies some `reachable`, or to a `hot` state of some spec (NOT REACHED)
  2  command-line usage error
  3  no bug, but no pass either: the check stopped at a limit (INCOMPLETE), every run was
     discarded by a false `assume`, the model declares no test (NOTHING CHECKED), or some
     invariant was not checked (INVARIANTS NOT CHECKED, only with --invariants)

Without --invariants, `p check` does not evaluate `invariant`, `init-condition`, `axiom` and
`reachable`, and says so if the model has any. `p verify` uses the first three in proofs.
What a test itself says is evaluated in any case: `reachable name: e;` has to be reached by this
test, and `expect violation X;`, for an invariant or a spec X, has to be found. A test with
`expect violation` looks for nothing else, and reports the other bugs that it meets as notes.

A model without a `test` is checked only if it has a machine `Main` without a parameter. That
check starts with this machine, includes every machine and spec, and is called `Default`.

Foreign Rust options:
  --allow-foreign                Opt-in to compiling and executing external Rust .rs foreign modules
  --foreign-rs <FILE.rs...>      Rust foreign implementation files (requires --allow-foreign)
  --foreign-cache-dir <dir>      Override isolated XDG foreign build cache directory
";

/// What checking one project gave.
struct Checked {
    exit_code: i32,
    /// For the one JSON document. `None` if the command printed something else.
    reports: Option<Vec<CheckReport>>,
}

impl Checked {
    fn ended(exit_code: i32) -> Self {
        Self {
            exit_code,
            reports: None,
        }
    }
}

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
        Err(msg) => return usage_error(host, &msg),
    };
    let checked = if opts.all {
        check_all(args, &opts, host)
    } else {
        match in_project(args, &opts, host) {
            Ok(opts) => check_project(&opts, host),
            Err(refused) => refuse(host, &opts, refused),
        }
    };
    if opts.json
        && let Some(reports) = checked.reports
    {
        host.write_stdout(&format!("{}\n", render_check_json(reports)));
    }
    checked.exit_code
}

fn usage_error(host: &mut dyn Host, text: &str) -> i32 {
    host.write_stderr(&format!("error: {text}\n"));
    2
}

/// `args` with the settings of the project's `p.toml` in front of them, so that `args` win. Reports
/// a mistake and returns the exit code.
pub fn with_project_settings(args: &[String], host: &mut dyn Host) -> Result<Vec<String>, i32> {
    let opts = match parse_check_args(args) {
        Ok(Some(opts)) => opts,
        Ok(None) => return Ok(args.to_vec()),
        Err(text) => return Err(usage_error(host, &text)),
    };
    match settings(host, &opts) {
        Ok(ProjectSettings { args: first, .. }) => Ok([&first, args].concat()),
        Err(refused) => {
            let checked = refuse(host, &opts, refused);
            if opts.json
                && let Some(reports) = checked.reports
            {
                host.write_stdout(&format!("{}\n", render_check_json(reports)));
            }
            Err(checked.exit_code)
        }
    }
}

/// The options for the project that `opts` name: its settings, and then `args`.
fn in_project(
    args: &[String],
    opts: &CheckCliOptions,
    host: &dyn Host,
) -> Result<CheckCliOptions, Refused> {
    let ProjectSettings {
        project,
        args: first,
    } = settings(host, opts)?;
    let parse = |args: &[String]| {
        let parsed = parse_check_args(args).map_err(Refused::Usage)?;
        Ok(parsed.expect("no setting and no option before it asked for help"))
    };
    let mut together = parse(&[&first, args].concat())?;
    let defaults = parse(&first)?;

    // A replay has to say what differs from the plain command in this project.
    let mut options = String::new();
    if let Some(profile) = &opts.profile {
        options += &format!("--profile {profile} ");
    }
    if together.config.default_buffer != defaults.config.default_buffer {
        options += &format!(
            "--default-buffer {} ",
            together.config.default_buffer.name()
        );
    }
    match (defaults.config.invariants, together.config.invariants) {
        (false, true) => options += "--invariants ",
        (true, false) => options += "--no-invariants ",
        _ => {}
    }
    together.replay_options = options;
    together.project = project;
    Ok(together)
}

/// Says why nothing was checked.
fn refuse(host: &mut dyn Host, opts: &CheckCliOptions, refused: Refused) -> Checked {
    match refused {
        Refused::Usage(text) => Checked::ended(usage_error(host, &text)),
        Refused::Project(failed) => not_run(host, opts, &failed.source_map, &failed.diagnostics),
    }
}

/// Checks all projects of a workspace.
fn check_all(args: &[String], all: &CheckCliOptions, host: &mut dyn Host) -> Checked {
    let for_one = [
        ("a list of .p files", !all.compile.pfiles.is_empty()),
        ("-tc", all.test_case.is_some()),
        ("--list-tests", all.list_tests),
        ("--mutation", all.mutation),
        ("--legacy-output", all.legacy_output),
        ("--outdir", all.out_dir.is_some()),
    ];
    if let Some((option, _)) = for_one.iter().find(|(_, given)| *given) {
        let text = format!("{option} is for one project, so it does not work with --all");
        return Checked::ended(usage_error(host, &text));
    }
    let workspace = find_workspace(&HostProjectFs(host), all.compile.pproj.as_deref());
    let files = match workspace {
        Ok(workspace) => workspace.projects,
        Err(failed) => return refuse(host, all, Refused::Project(failed)),
    };

    // A mistake in a later `p.toml` should not show up after an hour.
    let (mut projects, mut refused): (Vec<CheckCliOptions>, Vec<Checked>) = Default::default();
    for file in files {
        let mut one = all.clone();
        one.compile.pproj = Some(file.clone());
        match in_project(args, &one, host) {
            Ok(mut opts) => {
                opts.compile.pproj = Some(file.clone());
                let same_name = |other: &&CheckCliOptions| other.project == opts.project;
                if let (Some(name), Some(other)) = (&opts.project, projects.iter().find(same_name))
                {
                    let other = other.compile.pproj.as_deref().unwrap_or_default();
                    let text =
                        format!("two projects have the name '{name}': '{other}' and '{file}'");
                    let error = p_diag::Diagnostic::bare_error(text)
                        .with_code(p_diag::codes::P_INVALID_TOML);
                    refused.push(refuse(host, &one, Refused::Project(error.into())));
                }
                projects.push(opts);
            }
            Err(why) => refused.push(refuse(host, &one, why)),
        }
    }
    if !refused.is_empty() {
        return together(refused);
    }

    let (mut results, mut ended) = (Vec::new(), Vec::new());
    for opts in &projects {
        let name = opts.project.as_ref().or(opts.compile.pproj.as_ref());
        let name = name.cloned().unwrap_or_default();
        if opts.mermaid {
            host.write_stdout(&format!("# {name}\n\n"));
        } else if !opts.json && !opts.ndjson {
            host.write_stdout(&format!("Project {name}\n"));
        }
        let mut checked = check_project(opts, host);
        if checked.exit_code == 2 {
            // Its settings do not fit its tests. The command itself is right.
            checked.exit_code = 1;
        }
        if !(opts.json || opts.ndjson || opts.mermaid) {
            host.write_stdout("\n");
        }
        ended.push((name, checked.exit_code));
        results.push(checked);
    }
    if !(all.json || all.ndjson || all.mermaid) {
        host.write_stdout(&format!("{}\n", summary(&ended)));
    }
    together(results)
}

/// One line for the exit codes of all projects.
fn summary(ended: &[(String, i32)]) -> String {
    let with = |wanted: i32| -> Vec<&str> {
        let names = ended.iter().filter(|(_, code)| *code == wanted);
        names.map(|(name, _)| name.as_str()).collect()
    };
    let mut line = format!("Projects: {} passed", with(0).len());
    for (what, code) in [("failed", 1), ("inconclusive", 3)] {
        let names = with(code);
        if !names.is_empty() {
            line += &format!(", {} {what} ({})", names.len(), names.join(", "));
        }
    }
    line
}

/// A project that failed counts more than one that is only inconclusive.
fn together(results: Vec<Checked>) -> Checked {
    let codes = results.iter().map(|checked| checked.exit_code);
    let exit_code = codes.filter(|code| *code != 0).min().unwrap_or(0);
    let reports = results.into_iter().filter_map(|checked| checked.reports);
    Checked {
        exit_code,
        reports: Some(reports.flatten().collect()),
    }
}

/// Runs the command for one project or for single files.
fn check_project(opts: &CheckCliOptions, host: &mut dyn Host) -> Checked {
    // 1. Compile P project -> Core P IR.
    let compiled = compile(host, &opts.compile);
    if !compiled.ok || compiled.core_ir.is_none() {
        return not_run(host, opts, &compiled.source_map, &compiled.diagnostics);
    }
    let core = compiled.core_ir.as_ref().unwrap();
    // The tests in such a file do not run, and no report says so.
    let outside = |d: &&p_diag::Diagnostic| d.code == Some(p_diag::codes::P_FILE_OUTSIDE);
    for warning in compiled.diagnostics.iter().filter(outside) {
        host.write_stderr(&warning.render_pretty(&compiled.source_map));
    }
    let foreign = compiled.project.iter().flat_map(|p| &p.rust_foreign_files);
    if opts.all
        && !opts.compile.ignore_foreign_files
        && let Some(file) = foreign.into_iter().next()
    {
        let error = p_diag::Diagnostic::bare_error(format!(
            "the project has Rust code ('{file}'), which --all does not run"
        ));
        let help = "check this project on its own, with --allow-foreign";
        return not_run(host, opts, &compiled.source_map, &[error.with_help(help)]);
    }

    // 2. Compile Core P IR -> immutable bytecode `Arc<Code>`.
    let code = match compile_program(core) {
        Ok(c) => c,
        Err(diags) => return not_run(host, opts, &compiled.source_map, &diags),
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
        return Checked::ended(0);
    }

    // 4. Select plan(s) to check.
    let selected_indices = match select_plans(&code, opts.test_case.as_deref()) {
        Ok(indices) => indices,
        Err(msg) => {
            let error = p_diag::Diagnostic::bare_error(msg);
            return not_run(host, opts, &compiled.source_map, &[error]);
        }
    };

    if selected_indices.is_empty() {
        let mut report = CheckReport::no_tests(opts.mode.clone());
        report.project = opts.project.clone();
        report.not_evaluated = NotEvaluated::of(core);
        emit_report(host, opts, &report, None, false);
        return Checked {
            exit_code: exit_code_for([&report]),
            reports: Some(vec![report]),
        };
    }

    // Mutation testing asks which changes of the model the specs notice, and a test that expects a
    // violation fails without any change.
    let mut selected_indices = selected_indices;
    if opts.mutation {
        selected_indices.retain(|&i| {
            let test = &core.plans[i];
            if test.expect.is_some() {
                host.write_stderr(&format!(
                    "note: mutation testing leaves out test '{}', which expects a violation\n",
                    test.name
                ));
            }
            test.expect.is_none()
        });
        if selected_indices.is_empty() {
            host.write_stderr("error: no test is left for mutation testing\n");
            return Checked::ended(2);
        }
    } else if opts.mode == "feedbackpct" {
        let own = |i: &&usize| {
            let test = &core.plans[**i];
            test.expect.is_some() || !test.reachables.is_empty()
        };
        if let Some(&i) = selected_indices.iter().find(own) {
            host.write_stderr(&format!(
                "error: test '{}' has an `expect violation` or a `reachable`, which does not work \
                 with --mode feedbackpct; use bugfinding, pex, bfs, iddfs or auto\n",
                core.plans[i].name
            ));
            return Checked::ended(2);
        }
    }

    // 5. Run selected verification engine on each selected plan.
    let registry = Arc::new(ForeignRegistry::new());
    let several = opts.all || selected_indices.len() > 1;
    let not_run = runnable_plans(&code).count() - selected_indices.len();
    // The traces of the last reports, which wait for the other tests: a later test may reach or
    // check what one of them did not.
    let mut waiting: Vec<Option<ExecutionTrace>> = Vec::new();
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
                report.project = opts.project.clone();
                emit_report(host, opts, &report, None, several);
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
                    return Checked::ended(1);
                }
            }
            let mut report = match fb.to_check_report() {
                Ok(r) => r,
                Err(e) => {
                    host.write_stderr(&format!("error: failed to build check report: {e}\n"));
                    return Checked::ended(1);
                }
            };
            report.project = opts.project.clone();
            report.replay_options = opts.replay_options.clone();
            report.lints = lint_out.json_diagnostics;
            report.not_evaluated = NotEvaluated::of(core);
            report.reductions_without_effect = reductions_for_random(&opts.explicit);
            report.apply_expect_bug(opts.explicit.expect_bug);
            emit_report(host, opts, &report, fb.first_bug_trace.as_ref(), several);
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
            "pex" | "explicit" | "dfs" | "bfs" | "iddfs" | "auto" => {
                ExplicitEngine::run_with_context(
                    core,
                    Arc::clone(&code),
                    plan_idx,
                    Arc::clone(&registry),
                    Some(&compiled.source_map),
                    &opts.explicit,
                )
                .check
            }
            _ => {
                let mut bf_out = if opts.ndjson {
                    let mut progress_cb = |ev: ProgressEvent| {
                        host.write_stdout(&format!(
                            "{}\n",
                            render_ndjson_progress(&ev, opts.project.as_deref())
                        ));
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
                bf_out.report.reductions_without_effect = reductions_for_random(&opts.explicit);
                bf_out.report.apply_expect_bug(opts.explicit.expect_bug);
                bf_out
            }
        };

        outcome.report.project = opts.project.clone();
        outcome.report.replay_options = opts.replay_options.clone();
        // The report of a test that expects a violation says that nothing else was checked.
        if !opts.config.invariants && outcome.report.expected_violation.is_none() {
            outcome.report.not_evaluated = NotEvaluated::of(core);
        }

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
                return Checked::ended(1);
            }
            if let Err(e) = host.write_file(&trace_json_path, &legacy.trace_json) {
                host.write_stderr(&format!(
                    "error: failed to write '{trace_json_path}': {e}\n"
                ));
                return Checked::ended(1);
            }
            if let Err(e) = host.write_file(&cov_path, &legacy.coverage_txt) {
                host.write_stderr(&format!("error: failed to write '{cov_path}': {e}\n"));
                return Checked::ended(1);
            }
        }

        // 7. Render selected primary view to stdout.
        if !waiting.is_empty() || outcome.report.waits_for_other_tests() {
            waiting.push(outcome.trace);
        } else {
            let trace = outcome.trace.as_ref();
            emit_report(host, opts, &outcome.report, trace, several);
        }
        reports.push(outcome.report);
    }
    if !waiting.is_empty() {
        combine_tests(&mut reports, not_run);
        for report in &mut reports {
            report.apply_expect_bug(opts.explicit.expect_bug);
        }
        let printed = reports.len() - waiting.len();
        for (report, trace) in reports[printed..].iter().zip(&waiting) {
            emit_report(host, opts, report, trace.as_ref(), several);
        }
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
        return Checked::ended(i32::from(!ok));
    }

    Checked {
        exit_code: exit_code_for(&reports),
        reports: Some(reports),
    }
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

/// The reductions in `config`, none of which random testing can use.
fn reductions_for_random(config: &ExplicitConfig) -> Vec<ReductionWithoutEffect> {
    [
        ("dpor", config.enable_dpor),
        ("symmetry", config.enable_symmetry),
        ("scalarset", config.enable_scalarset),
    ]
    .into_iter()
    .filter(|(_, asked_for)| *asked_for)
    .map(|(reduction, _)| ReductionWithoutEffect {
        reduction: reduction.to_string(),
        reason: "only an exhaustive search uses it (--mode pex)".to_string(),
    })
    .collect()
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

/// The result if nothing could be checked, for the reasons in `diagnostics`.
fn not_run(
    host: &mut dyn Host,
    opts: &CheckCliOptions,
    sm: &p_span::SourceMap,
    diagnostics: &[p_diag::Diagnostic],
) -> Checked {
    let json_diags = diagnostics.iter().map(|d| d.to_json(sm)).collect();
    let test_case = opts.test_case.clone().unwrap_or_default();
    let mut report = CheckReport::not_run(test_case, opts.mode.clone(), json_diags);
    report.project = opts.project.clone();
    if opts.ndjson {
        host.write_stdout(&format!("{}\n", render_ndjson_final(&report)));
    } else if !opts.json {
        for d in diagnostics {
            if d.severity == Severity::Error || d.severity == Severity::Warning {
                host.write_stderr(&d.render_pretty(sm));
            }
        }
    }
    Checked {
        exit_code: 1,
        reports: Some(vec![report]),
    }
}

/// What `--mermaid` shows when there is no trace to draw.
fn mermaid_note(report: &CheckReport) -> String {
    let result = match report.verdict {
        Verdict::Pass => "passed",
        Verdict::Incomplete => "did not finish",
        Verdict::InvariantsNotChecked => "did not check every invariant",
        Verdict::NotReached => "did not get everywhere that it has to",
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
