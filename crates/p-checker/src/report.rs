//! Canonical `CheckReport` and `ExecutionTrace` IR (Contract 2, `schema_version = 3`).
//!
//! Single data model rendered by 4 pure views (text, `--json`/`--ndjson`, Mermaid, `--legacy-output`).

use p_diag::{JsonDiagnostic, JsonSpan};
use p_ir::{CoreProgram, Expected};
use p_vm::BufferKind;
use serde::{Deserialize, Serialize};

use crate::expectation::{OtherBug, OtherBugs};
use crate::limits::LimitHit;
use crate::properties::{PropertyReport, PropertyStatus, ViolatedProperty};

/// Version of the `CheckReport` JSON shape.
///
/// Version 3 put the reports of all selected tests into one [`CheckRunReport`]. The report of one
/// test, which is also what an NDJSON result line holds, got the verdict `no_tests` and the
/// optional fields `not_evaluated`, `specs_without_events` and `reductions_without_effect`. Later
/// it got `default_buffer`, and `mode` no longer ends in `-bag`. Later still it got `properties`,
/// `bug.property`, the verdict `invariants_not_checked` and the bug categories for `--invariants`,
/// then the verdict `not_reached`, and in `properties` the fields `reached_by` and `checked_by`.
/// For a test with `expect violation X;` it got `expected_violation` and the verdict
/// `expected_bug_not_found`; if the violation is found, `verdict` is `bug` and `ok` is true.
/// `liveness.specs` says how often each spec became hot, and the verdict `not_reached` is also for
/// one that never does. `project` is the name of a project with a `p.toml`.
///
/// Version 2 added `verdict`, `limits`, `exploration` and `liveness`, made `coverage` nullable,
/// and leaves out `schedules_explored` for exhaustive searches, which have no schedules.
pub const CHECK_SCHEMA_VERSION: u32 = 3;

/// Exact bug categories aligned with `Src/PeasyAI` (no regex scraping).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BugCategory {
    NullTarget,
    UnhandledEvent,
    AssertionFailure,
    Deadlock,
    LivenessViolation,
    /// Only with `--invariants`, as the two that follow.
    InvariantViolation,
    InitConditionViolation,
    AxiomViolation,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraceStep {
    pub step: usize,
    pub kind: String,
    pub machine: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub event: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub target: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub payload: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExecutionTrace {
    pub test_case: String,
    pub seed: u64,
    pub steps: Vec<TraceStep>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BugSummary {
    pub category: BugCategory,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub failing_machine: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub event: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub sender: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub span: Option<JsonSpan>,
    pub shrunk_steps: usize,
    pub original_steps: usize,
    pub shrunk_trace_summary: Vec<TraceStep>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub full_trace_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub property: Option<ViolatedProperty>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CoverageSummary {
    pub statements_pct: f64,
    pub branches_pct: f64,
    pub uncovered_handlers: Vec<String>,
    pub uncovered_states: Vec<String>,
    /// Set if only the first schedules were measured, plus the failing one.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub schedules_sampled: Option<usize>,
}

/// What a check concluded. Only [`Verdict::Pass`] is a pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// No bug. For an exhaustive mode: every behaviour of the model was explored. For random
    /// testing: every requested schedule was run, which says nothing about other schedules.
    Pass,
    /// A bug was found.
    Bug,
    /// No bug, but the check stopped at a limit named in [`CheckReport::limits`].
    Incomplete,
    /// No bug, but every run was discarded by a false `assume`, so nothing was checked.
    AllRunsDiscarded,
    /// No bug, but `--invariants` was given and some invariant was not checked, by this test or by
    /// one that can; [`CheckReport::properties`] says which and why.
    InvariantsNotChecked,
    /// No bug, but the check got to no state that satisfies some `reachable`, or to no `hot` state
    /// of some spec that has one. [`CheckReport::properties`] or [`LivenessSummary::specs`] say how
    /// much that means: random testing does not see every state.
    NotReached,
    /// `--expect-bug` was given, or the test has `expect violation X;`, and the check finished
    /// without finding one.
    ExpectedBugNotFound,
    /// The check did not run: compile error, unknown test, or blocking lints (see `lints`).
    NotRun,
    /// The model compiles but declares no test, so nothing was checked.
    NoTests,
}

/// How much a check covered. Counts that an engine does not have are left out.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Exploration {
    /// `true` only if every behaviour of the model was explored, up to the reductions in use.
    pub exhaustive: bool,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub states: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub transitions: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub max_depth: Option<usize>,
    /// Runs (random testing) or steps (exhaustive search) ended by a false `assume`.
    #[serde(skip_serializing_if = "is_zero", default)]
    pub discarded_by_assume: usize,
    /// Random schedules that were still running when they reached `step_bound`.
    #[serde(skip_serializing_if = "is_zero", default)]
    pub schedules_cut_at_step_bound: usize,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub step_bound: Option<usize>,
    /// The lower bound of the unfair schedules, if a check runs both fair and unfair ones.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub unfair_step_bound: Option<usize>,
}

/// How infinite runs were checked against `hot` states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InfiniteRunCheck {
    /// Every fair cycle of the state graph was examined.
    Cycles,
    /// A spec that stays hot for more than `threshold` steps of a fair schedule is reported.
    Threshold,
    /// Not examined; `reason` says why.
    NotChecked,
}

/// What was checked about specs with `hot` states. Absent if the test attaches no such spec.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LivenessSummary {
    pub infinite_runs: InfiniteRunCheck,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub threshold: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub reason: Option<String>,
    /// How often each spec with `hot` states got into one, in all runs together.
    #[serde(default)]
    pub specs: Vec<HotSpec>,
}

/// A spec with `hot` states. If it never gets into one, nothing was ever pending, and the check
/// says nothing about whether it ends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotSpec {
    pub name: String,
    /// In all runs of random testing, or all steps that an exhaustive search tried.
    pub became_hot: u64,
    /// If it never became hot here: another test of the same command in which it did.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub hot_in: Option<String>,
    /// If it became hot in no test: how much that means.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub reason: Option<String>,
}

impl HotSpec {
    /// Whether this makes the check fail: it became hot in no test.
    pub fn is_unreached(&self) -> bool {
        self.became_hot == 0 && self.hot_in.is_none()
    }

    fn describe(&self) -> String {
        let name = &self.name;
        match (self.became_hot, &self.hot_in) {
            (0, Some(test)) => {
                format!("Spec {name} never became hot here; it does in test `{test}`.")
            }
            (0, None) => {
                let reason = self.reason.as_deref().unwrap_or("no reason is known");
                format!("Spec {name} never became hot, so its liveness was not checked: {reason}.")
            }
            (1, _) => format!("Spec {name} became hot once."),
            (n, _) => format!("Spec {name} became hot {n} times."),
        }
    }
}

/// Declarations about the reachable states that `p check` does not look at without `--invariants`,
/// whatever its verdict says.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotEvaluated {
    pub invariants: usize,
    pub init_conditions: usize,
    pub axioms: usize,
    #[serde(default)]
    pub reachables: usize,
}

impl NotEvaluated {
    pub fn of(core: &CoreProgram) -> Self {
        Self {
            invariants: core.verif.invariants.len(),
            init_conditions: core.verif.inits.len(),
            axioms: core.verif.axioms.len(),
            // A test evaluates its own ones without being asked.
            reachables: (core.verif.reachables.iter())
                .filter(|r| r.test.is_none())
                .count(),
        }
    }

    fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    fn note(&self) -> String {
        let counts = [
            (self.invariants, "`invariant`"),
            (self.init_conditions, "`init-condition`"),
            (self.axioms, "`axiom`"),
            (self.reachables, "`reachable`"),
        ];
        let counts: Vec<String> = counts
            .iter()
            .filter(|(n, _)| *n > 0)
            .map(|(n, what)| format!("{n} {what}"))
            .collect();
        format!(
            "Not evaluated: {} declaration(s). `p check --invariants` evaluates them in the tests.",
            counts.join(", ")
        )
    }
}

/// A reduction that was asked for but made the search no smaller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReductionWithoutEffect {
    /// The command-line option without its dashes: `dpor`, `symmetry` or `scalarset`.
    pub reduction: String,
    pub reason: String,
}

impl CheckReport {
    /// One sentence per thing that the reader must know to judge the verdict: what was covered,
    /// what was not, and why. Used by the text views.
    pub fn notes(&self) -> Vec<String> {
        let mut notes = Vec::new();
        let ex = &self.exploration;
        match self.verdict {
            Verdict::ExpectedBugNotFound | Verdict::Bug if self.expected_violation.is_some() => {}
            Verdict::Pass if ex.exhaustive => {
                notes.push("Every behaviour of the model was explored.".to_string());
            }
            Verdict::Pass => notes.push(format!(
                "Random testing: {} schedule(s) showed no bug; other schedules were not tried.",
                self.schedules_explored
            )),
            Verdict::Incomplete => {
                notes.push("The check did not finish, so this is not a pass.".to_string());
            }
            Verdict::AllRunsDiscarded => notes.push(
                "Every run was discarded by a false `assume`, so nothing was checked.".to_string(),
            ),
            Verdict::InvariantsNotChecked => {
                let missing = |kind: &str| {
                    let all = self.properties.iter().filter(|p| p.is_missing());
                    all.filter(|p| p.kind == kind).count()
                };
                let what = match (missing("invariant"), missing("reachable")) {
                    (n, 0) => format!("{n} invariant(s)"),
                    (0, m) => format!("{m} `reachable` declaration(s)"),
                    (n, m) => format!("{n} invariant(s) and {m} `reachable` declaration(s)"),
                };
                notes.push(format!("{what} were not checked, so this is not a pass."));
            }
            Verdict::NotReached => {
                let missing = self.properties.iter().filter(|p| p.is_unreached());
                let names: Vec<String> = missing.map(|p| format!("`{}`", p.name)).collect();
                if !names.is_empty() {
                    notes.push(format!(
                        "The check got to no state that satisfies the `reachable` {}, so this is not a pass.",
                        names.join(", ")
                    ));
                }
            }
            Verdict::ExpectedBugNotFound => {
                notes.push("A bug was expected (--expect-bug), but none was found.".to_string());
            }
            Verdict::Bug if self.ok => {
                notes.push("A bug was expected (--expect-bug) and found.".to_string());
            }
            Verdict::NoTests => notes.push(
                "The model declares no `test`, so nothing was checked. Without a test, only a \
                 machine `Main` can be run, and only if it takes no parameter and the system reads \
                 no global `param`."
                    .to_string(),
            ),
            Verdict::Bug | Verdict::NotRun => {}
        }
        if let Some(expected) = &self.expected_violation {
            let result = match self.verdict {
                Verdict::Bug => "and it was found".to_string(),
                Verdict::ExpectedBugNotFound if ex.exhaustive => {
                    "but no behaviour of the model shows one".to_string()
                }
                Verdict::ExpectedBugNotFound => {
                    let n = self.schedules_explored;
                    format!("but none of the {n} schedule(s) showed one")
                }
                _ => "but none was found so far".to_string(),
            };
            notes.push(format!(
                "The test expects a violation of {} `{}`, {result}. It checks nothing else.",
                expected.kind, expected.name
            ));
            for bug in &expected.other_bugs {
                notes.push(format!("Another bug on the way: {}", bug.message));
            }
        }
        for hit in &self.limits {
            notes.push(hit.describe());
        }
        if ex.states.is_some() && self.schedules_explored > 0 && self.verdict != Verdict::Bug {
            notes.push(format!(
                "What the search left open was sampled with {} random schedule(s).",
                self.schedules_explored
            ));
        }
        if let (true, Some(bound)) = (ex.schedules_cut_at_step_bound > 0, ex.step_bound) {
            let bound = match ex.unfair_step_bound {
                Some(unfair) if unfair != bound => {
                    format!("{bound} for fair schedules, {unfair} for others")
                }
                _ => bound.to_string(),
            };
            notes.push(format!(
                "{} schedule(s) were still running at the step bound ({bound}).",
                ex.schedules_cut_at_step_bound
            ));
        } else if ex.schedules_cut_at_step_bound > 0 {
            notes.push(format!(
                "{} schedule(s) were still running at the step bound.",
                ex.schedules_cut_at_step_bound
            ));
        }
        if ex.discarded_by_assume > 0 && self.verdict != Verdict::AllRunsDiscarded {
            notes.push(format!(
                "{} {} ended by a false `assume`.",
                ex.discarded_by_assume,
                if ex.states.is_some() {
                    "step(s)"
                } else {
                    "schedule(s)"
                }
            ));
        }
        if let Some(live) = &self.liveness
            && live.infinite_runs == InfiniteRunCheck::NotChecked
        {
            notes.push(format!(
                "Liveness was checked only where runs end, not for specs that stay hot forever: {}.",
                live.reason.as_deref().unwrap_or("not supported here")
            ));
        }
        for unused in &self.reductions_without_effect {
            notes.push(format!(
                "--{} had no effect: {}.",
                unused.reduction, unused.reason
            ));
        }
        if self.verdict != Verdict::Bug || self.expected_violation.is_some() {
            notes.extend(self.hot_specs().iter().map(HotSpec::describe));
        }
        if !self.specs_without_events.is_empty() {
            notes.push(format!(
                "No event reached spec {} in any run, so this check says nothing about it.",
                self.specs_without_events.join(", ")
            ));
        }
        if !self.not_evaluated.is_empty() {
            notes.push(self.not_evaluated.note());
        }
        notes
    }
}

impl LivenessSummary {
    pub fn cycles() -> Self {
        Self {
            infinite_runs: InfiniteRunCheck::Cycles,
            threshold: None,
            reason: None,
            specs: Vec::new(),
        }
    }

    pub fn threshold(steps: usize) -> Self {
        Self {
            infinite_runs: InfiniteRunCheck::Threshold,
            threshold: Some(steps),
            reason: None,
            specs: Vec::new(),
        }
    }

    pub fn not_checked(reason: impl Into<String>) -> Self {
        Self {
            infinite_runs: InfiniteRunCheck::NotChecked,
            threshold: None,
            reason: Some(reason.into()),
            specs: Vec::new(),
        }
    }
}

fn queue() -> String {
    BufferKind::Queue.name().to_string()
}

#[allow(clippy::trivially_copy_pass_by_ref)] // signature required by serde
fn is_zero(n: &usize) -> bool {
    *n == 0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckReport {
    pub schema_version: u32,
    /// The name of the project, if it has a `p.toml`.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub project: Option<String>,
    /// `true` for a pass, or for a bug that `--expect-bug` asked for.
    pub ok: bool,
    pub verdict: Verdict,
    pub test_case: String,
    /// The engine that ran.
    pub mode: String,
    /// The buffer of machines that do not declare one: `queue`, `perSender` or `bag`.
    #[serde(default = "queue")]
    pub default_buffer: String,
    /// Random schedules run; 0 (and absent from JSON) if the mode has no schedules.
    #[serde(skip_serializing_if = "is_zero", default)]
    pub schedules_explored: usize,
    /// Limits that cut the check short. Never empty when `verdict` is `incomplete`.
    #[serde(default)]
    pub limits: Vec<LimitHit>,
    #[serde(default)]
    pub exploration: Exploration,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub liveness: Option<LivenessSummary>,
    /// Attached specs that received no event in any run, so that the check says nothing about them.
    /// Left out, like an empty list, if a bug ended the check early.
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub specs_without_events: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub reductions_without_effect: Vec<ReductionWithoutEffect>,
    /// Left out if the model has no such declarations, and with `--invariants`.
    #[serde(skip_serializing_if = "NotEvaluated::is_empty", default)]
    pub not_evaluated: NotEvaluated,
    /// With `--invariants`: the result for each `invariant`, `init-condition`, `axiom` and
    /// `reachable`.
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub properties: Vec<PropertyReport>,
    /// The options that a replay needs in addition to `--strategy`, each with a space behind it.
    #[serde(skip)]
    pub replay_options: String,
    /// For a test with `expect violation X;`. Then `bug` is that violation, and `ok` says whether
    /// it was found.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub expected_violation: Option<ExpectedViolation>,
    pub bugs_found: usize,
    pub lints: Vec<JsonDiagnostic>,
    pub bug: Option<BugSummary>,
    /// Value for `--strategy` that runs the failing schedule again, given the same limits and the
    /// same `--default-buffer`.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub replay: Option<String>,
    /// `None` if this engine did not measure coverage.
    pub coverage: Option<CoverageSummary>,
    pub scenarios: Option<serde_json::Value>,
}

impl CheckReport {
    /// The same report, for a run in which machines without a declared buffer have `kind`.
    pub fn with_default_buffer(mut self, kind: BufferKind) -> Self {
        self.default_buffer = kind.name().to_string();
        self
    }

    /// A report without findings; [`Self::settle`] decides the verdict once the rest is filled in.
    pub fn new(test_case: impl Into<String>, mode: impl Into<String>) -> Self {
        Self {
            schema_version: CHECK_SCHEMA_VERSION,
            project: None,
            ok: true,
            verdict: Verdict::Pass,
            test_case: test_case.into(),
            mode: mode.into(),
            default_buffer: queue(),
            schedules_explored: 0,
            limits: Vec::new(),
            exploration: Exploration::default(),
            liveness: None,
            specs_without_events: Vec::new(),
            reductions_without_effect: Vec::new(),
            not_evaluated: NotEvaluated::default(),
            properties: Vec::new(),
            replay_options: String::new(),
            expected_violation: None,
            bugs_found: 0,
            lints: Vec::new(),
            bug: None,
            replay: None,
            coverage: None,
            scenarios: None,
        }
    }

    pub fn passed(test_case: impl Into<String>, schedules_explored: usize) -> Self {
        Self {
            schedules_explored,
            ..Self::new(test_case, "bugfinding")
        }
    }

    /// The report of a check that did not run, for the reasons in `lints`.
    pub fn not_run(
        test_case: impl Into<String>,
        mode: impl Into<String>,
        lints: Vec<JsonDiagnostic>,
    ) -> Self {
        Self {
            ok: false,
            verdict: Verdict::NotRun,
            lints,
            ..Self::new(test_case, mode)
        }
    }

    /// The report for a model without tests. It has no test case to name.
    pub fn no_tests(mode: impl Into<String>) -> Self {
        Self {
            ok: false,
            verdict: Verdict::NoTests,
            ..Self::new("", mode)
        }
    }

    /// Sets `verdict` and `ok` from what was found, in order of what the user must know first:
    /// a bug stands even if the search was cut short; nothing else counts if it was.
    #[must_use]
    pub fn settle(mut self, all_runs_discarded: bool) -> Self {
        let why_not_reached = if self.bugs_found > 0 {
            "the check stopped at the bug"
        } else if !self.limits.is_empty() {
            "the check did not finish"
        } else if self.exploration.exhaustive {
            "every state was explored, so this test never gets there"
        } else {
            "random testing does not see every state, so more schedules may get there"
        };
        for p in self.properties.iter_mut().filter(|p| p.is_unreached()) {
            p.reason = Some(why_not_reached.to_string());
        }
        let specs = self.liveness.iter_mut().flat_map(|l| &mut l.specs);
        for spec in specs.filter(|s| s.is_unreached()) {
            spec.reason = Some(why_not_reached.to_string());
        }
        self.verdict = if self.bugs_found > 0 {
            Verdict::Bug
        } else if !self.limits.is_empty() {
            Verdict::Incomplete
        } else if all_runs_discarded {
            Verdict::AllRunsDiscarded
        } else {
            self.verdict_on_properties()
        };
        self.ok = self.verdict == Verdict::Pass;
        if self.verdict == Verdict::Bug {
            self.specs_without_events.clear();
        }
        self.apply_expect_bug(false);
        self
    }

    /// The specs of the test that have `hot` states.
    pub fn hot_specs(&self) -> &[HotSpec] {
        self.liveness.as_ref().map_or(&[], |l| &l.specs)
    }

    /// What the check got to, or what it did not get to if `reached` is false: each `reachable` and
    /// each spec with `hot` states, by kind and name.
    pub(crate) fn goals(&self, reached: bool) -> Vec<(&'static str, String)> {
        let states = (self.properties.iter()).filter(|p| match reached {
            true => p.status == PropertyStatus::Reached,
            false => p.is_unreached(),
        });
        let specs = (self.hot_specs().iter()).filter(|s| match reached {
            true => s.became_hot > 0,
            false => s.is_unreached(),
        });
        (states.map(|p| ("reachable", p.name.clone())))
            .chain(specs.map(|s| ("spec", s.name.clone())))
            .collect()
    }

    fn verdict_on_properties(&self) -> Verdict {
        if self.properties.iter().any(PropertyReport::is_unreached)
            || self.hot_specs().iter().any(HotSpec::is_unreached)
        {
            Verdict::NotReached
        } else if self.properties.iter().any(PropertyReport::is_missing) {
            Verdict::InvariantsNotChecked
        } else {
            Verdict::Pass
        }
    }

    /// Decides again after other tests were found to reach or check what this one does not.
    pub(crate) fn judge_properties_again(&mut self) {
        if matches!(
            self.verdict,
            Verdict::NotReached | Verdict::InvariantsNotChecked
        ) {
            self.verdict = self.verdict_on_properties();
            self.ok = self.verdict == Verdict::Pass;
        }
    }

    /// Applies `--expect-bug` or `expect violation X;`: a real bug is success, and a finished check
    /// without one is failure. A check that proved nothing keeps its verdict. No bug is ever made
    /// up.
    pub fn apply_expect_bug(&mut self, expect_bug: bool) {
        if !expect_bug && self.expected_violation.is_none() {
            return;
        }
        match self.verdict {
            Verdict::Bug => self.ok = true,
            Verdict::Pass | Verdict::NotReached => {
                self.verdict = Verdict::ExpectedBugNotFound;
                self.ok = false;
            }
            Verdict::Incomplete
            | Verdict::AllRunsDiscarded
            | Verdict::InvariantsNotChecked
            | Verdict::ExpectedBugNotFound
            | Verdict::NotRun
            | Verdict::NoTests => {}
        }
    }
}

/// What a test with `expect violation X;` is there to show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpectedViolation {
    pub name: String,
    /// `invariant` or `spec`.
    pub kind: String,
    /// What the search came across on its way: the first few different bugs.
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub other_bugs: Vec<OtherBug>,
}

impl ExpectedViolation {
    pub(crate) fn of(expected: Option<&Expected>, other_bugs: OtherBugs) -> Option<Self> {
        expected.map(|it| Self {
            name: it.name().to_string(),
            kind: it.kind().to_string(),
            other_bugs: other_bugs.into_list(),
        })
    }

    /// Adds what another check of the same test came across.
    pub(crate) fn add(&mut self, more: &[OtherBug]) {
        let mut all = OtherBugs::default();
        for bug in self.other_bugs.iter().chain(more) {
            all.add(0, bug.category, bug.message.clone());
        }
        self.other_bugs = all.into_list();
    }
}

/// What `p check --json` prints: the reports of all selected tests, in the order they ran.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckRunReport {
    pub schema_version: u32,
    /// `true` if every report is ok.
    pub ok: bool,
    pub reports: Vec<CheckReport>,
}

impl CheckRunReport {
    pub fn new(reports: Vec<CheckReport>) -> Self {
        Self {
            schema_version: CHECK_SCHEMA_VERSION,
            ok: reports.iter().all(|r| r.ok),
            reports,
        }
    }
}

/// Exit code of `p check` for a finished set of reports.
///
/// `0`: every report is ok. `1`: a bug, an expected bug that is missing, a `reachable` that is not
/// reached, or a check that did not run. `3`: none of these, but at least one check did not finish,
/// checked nothing or left out an invariant, or the model has no tests.
pub fn exit_code_for<'a>(reports: impl IntoIterator<Item = &'a CheckReport>) -> i32 {
    let mut code = 0;
    for report in reports {
        if report.ok {
            continue;
        }
        match report.verdict {
            Verdict::Incomplete
            | Verdict::AllRunsDiscarded
            | Verdict::InvariantsNotChecked
            | Verdict::NoTests => {
                code = EXIT_INCONCLUSIVE;
            }
            _ => return 1,
        }
    }
    code
}

/// Exit code when no bug was found but the check cannot be called a pass.
pub const EXIT_INCONCLUSIVE: i32 = 3;
