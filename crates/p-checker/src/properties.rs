//! Invariants, init conditions, axioms and `reachable` in `p check` (`--invariants`). The
//! evaluation itself is in [`p_vm::property`].

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

use p_diag::JsonSpan;
use p_ir::CoreProgram;
use p_span::{SourceMap, Span};
use p_vm::code::Code;
use p_vm::property::{Properties, PropertyCounts, PropertyKind, PropertyWatch, Violation};
use p_vm::runtime::{Runtime, RuntimeConfig};
use p_vm::{MachineInstanceId, StepAction, VmError, VmStepper};
use serde::{Deserialize, Serialize};

use crate::bugfinding::prng::mix64;
use crate::explicit::ExplicitConfig;
use crate::quality::shrink::{RunEnd, classify_vm_error};
use crate::quality::trace_convert::span_to_json;
use crate::report::{BugCategory, CheckReport, HotSpec, ReductionWithoutEffect};

/// Steps to spend on finishing the paused handlers of one state.
const MAX_FINISHING_STEPS: usize = 1_000;
/// What such a step costs, compared with a case of an invariant.
const CASES_PER_STEP: usize = 10;

/// What a check found out about one declaration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PropertyStatus {
    /// Evaluated at least once, and true each time.
    Held,
    Violated,
    /// Never evaluated, or not in every state in which it should have been.
    NotChecked,
    /// For a `reachable`: some state satisfies it.
    Reached,
    /// For a `reachable`: no state of this test did. `reason` says how much that means.
    NotReached,
}

/// The result for one `invariant`, `init-condition`, `axiom` or `reachable`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PropertyReport {
    pub name: String,
    /// `invariant`, `init_condition`, `axiom` or `reachable`.
    pub kind: String,
    pub status: PropertyStatus,
    /// How often it was evaluated. The same state can count more than once.
    pub evaluations: u64,
    /// States in which it was left out, because evaluating it there takes too long.
    #[serde(skip_serializing_if = "is_zero", default)]
    pub states_left_out: u64,
    /// Evaluations that left out a machine with a field that had no value yet.
    #[serde(skip_serializing_if = "is_zero", default)]
    pub evaluations_without_some_machine: u64,
    /// Why it was not checked, or not reached.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub reason: Option<String>,
    /// The error because of which it had no value in some state. Left out if it was also false in
    /// some state.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub failure: Option<String>,
    /// For a `reachable` that is not reached here: another test of the same command that does.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub reached_by: Option<String>,
    /// For a declaration that is not checked here because this test does not check a spec that it
    /// reads: another test of the same command that evaluated it.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub checked_by: Option<String>,
    /// It is not checked here for that reason.
    #[serde(skip)]
    pub needs_other_test: bool,
    /// A `reachable` of the test itself, which no other test can reach for it.
    #[serde(skip)]
    pub of_this_test: bool,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub span: Option<JsonSpan>,
}

#[allow(clippy::trivially_copy_pass_by_ref)] // signature required by serde
fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// The declaration that a bug violates, with the values that show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViolatedProperty {
    pub name: String,
    pub kind: String,
    pub values: Vec<NamedValue>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NamedValue {
    /// A quantified variable or an expression of the declaration.
    pub name: String,
    pub value: String,
}

fn kind_name(kind: PropertyKind) -> &'static str {
    match kind {
        PropertyKind::Invariant => "invariant",
        PropertyKind::InitCondition => "init_condition",
        PropertyKind::Axiom => "axiom",
        PropertyKind::Reachable => "reachable",
    }
}

impl From<&Violation> for ViolatedProperty {
    fn from(v: &Violation) -> Self {
        Self {
            name: v.name.clone(),
            kind: kind_name(v.kind).to_string(),
            values: (v.values.iter())
                .map(|(name, value)| NamedValue {
                    name: name.clone(),
                    value: value.clone(),
                })
                .collect(),
        }
    }
}

impl PropertyReport {
    /// Whether this leaves the check without a verdict. Axioms and init conditions about functions
    /// without a body are normal, and say nothing about the runs.
    pub fn is_missing(&self) -> bool {
        self.status == PropertyStatus::NotChecked
            && self.checked_by.is_none()
            && matches!(self.kind.as_str(), "invariant" | "reachable")
    }

    /// Whether this makes the check fail: no test got to a state that satisfies the `reachable`.
    pub fn is_unreached(&self) -> bool {
        self.status == PropertyStatus::NotReached && self.reached_by.is_none()
    }

    /// Whether the result of another test can change what this one means.
    fn waits_for_other_tests(&self) -> bool {
        (self.is_unreached() && !self.of_this_test)
            || (self.needs_other_test && self.checked_by.is_none())
    }

    /// One line for the text report, such as `invariant Agree: held, evaluated 12 times`.
    pub fn describe(&self) -> String {
        let times = match self.evaluations {
            1 => "once".to_string(),
            n => format!("{n} times"),
        };
        let result = match self.status {
            PropertyStatus::Held => format!("held, evaluated {times}"),
            PropertyStatus::Violated => match &self.failure {
                Some(why) => format!("HAS NO VALUE in some state, evaluated {times}: {why}"),
                None => format!("VIOLATED, evaluated {times}"),
            },
            PropertyStatus::Reached => format!("reached, evaluated {times}"),
            PropertyStatus::NotReached => {
                let (title, why) = match &self.reached_by {
                    Some(test) => ("not reached here", format!("test `{test}` reaches it")),
                    None => ("NOT REACHED", self.reason.clone().unwrap_or_default()),
                };
                let mut line = format!("{title}, evaluated {times}: {why}");
                if let Some(failure) = &self.failure {
                    line.push_str(&format!("; in some state it had no value: {failure}"));
                }
                line
            }
            PropertyStatus::NotChecked => {
                let reason = self.reason.as_deref().unwrap_or("no reason is known");
                match &self.checked_by {
                    Some(test) => format!("not checked here: {reason}; test `{test}` checks it"),
                    None => format!("not checked: {reason}"),
                }
            }
        };
        // `axiom 2` stands for an axiom without a name.
        let mut line = if self.name.contains(' ') {
            format!("{}: {result}", self.name)
        } else {
            format!("{} {}: {result}", self.kind.replace('_', "-"), self.name)
        };
        if self.states_left_out > 0 && self.status != PropertyStatus::NotChecked {
            line.push_str(&format!(
                ", left out in {} state(s) because it takes long there",
                self.states_left_out
            ));
        }
        if self.evaluations_without_some_machine > 0 {
            line.push_str(&format!(
                " ({} of them without a machine that has a field without a value)",
                self.evaluations_without_some_machine
            ));
        }
        line
    }

    /// `found` is a state in which an invariant is false or a `reachable` is true. `all_states`
    /// means that the check claims to have seen every state.
    fn settle(&mut self, found: bool, all_states: bool, never: &str) {
        let missed = all_states && self.states_left_out > 0;
        let reachable = self.kind == "reachable";
        self.status = if found && reachable {
            PropertyStatus::Reached
        } else if found {
            PropertyStatus::Violated
        } else if self.reason.is_some() || self.evaluations == 0 || missed {
            PropertyStatus::NotChecked
        } else if reachable {
            PropertyStatus::NotReached
        } else {
            PropertyStatus::Held
        };
        if self.status == PropertyStatus::NotChecked && self.reason.is_none() {
            self.reason = Some(if self.states_left_out > 0 {
                format!("it has too many cases in {} state(s)", self.states_left_out)
            } else {
                never.to_string()
            });
        }
    }

    /// Adds the result of random testing to that of another check of the same test.
    fn add(&mut self, other: &Self) {
        self.evaluations += other.evaluations;
        self.states_left_out += other.states_left_out;
        self.evaluations_without_some_machine += other.evaluations_without_some_machine;
        self.failure = self.failure.take().or_else(|| other.failure.clone());
        let found = [self.status, other.status]
            .iter()
            .any(|s| matches!(s, PropertyStatus::Violated | PropertyStatus::Reached));
        // Unlike the others, this reason does not depend on the runs.
        if self.evaluations > 0 {
            self.reason = None;
        }
        let never = self.reason.take().unwrap_or_default();
        self.settle(found, false, &never);
    }
}

/// Adds the results of random testing to those of another check of the same test.
pub(crate) fn add_reports(to: &mut [PropertyReport], more: &[PropertyReport]) {
    for (a, b) in to.iter_mut().zip(more) {
        a.add(b);
    }
}

impl CheckReport {
    /// Whether [`combine_tests`] can change this report.
    pub fn waits_for_other_tests(&self) -> bool {
        (self.properties.iter()).any(PropertyReport::waits_for_other_tests)
            || self.hot_specs().iter().any(HotSpec::is_unreached)
    }
}

/// Some test has to reach a `reachable`, get a spec into a `hot` state, or check an invariant that
/// reads a spec, but not every test. Takes the reports of all tests of one command, of which the model has
/// `not_run` more.
pub fn combine_tests(reports: &mut [CheckReport], not_run: usize) {
    let (mut reached, mut evaluated) = (BTreeMap::new(), BTreeMap::new());
    // A test that expects a violation says nothing about where the invariant holds.
    let others = || (reports.iter()).filter(|r| r.expected_violation.is_none());
    let mut hot = BTreeMap::new();
    for report in others() {
        for spec in report.hot_specs().iter().filter(|s| s.became_hot > 0) {
            hot.entry(spec.name.clone())
                .or_insert_with(|| report.test_case.clone());
        }
    }
    let of_all = others().flat_map(|r| r.properties.iter().map(|p| (&r.test_case, p)));
    for (test, p) in of_all {
        if p.status == PropertyStatus::Reached {
            reached
                .entry(p.name.clone())
                .or_insert_with(|| test.clone());
        }
        if p.status != PropertyStatus::NotChecked {
            evaluated
                .entry(p.name.clone())
                .or_insert_with(|| test.clone());
        }
    }
    for report in reports {
        for p in (report.properties.iter_mut()).filter(|p| p.waits_for_other_tests()) {
            let by = if p.is_unreached() {
                p.reached_by = reached.get(&p.name).cloned();
                &p.reached_by
            } else {
                p.checked_by = reached.get(&p.name).or(evaluated.get(&p.name)).cloned();
                &p.checked_by
            };
            if let (None, Some(reason), 1..) = (by, &mut p.reason, not_run) {
                reason.push_str(&format!("; {not_run} other test(s) were not run"));
            }
        }
        let specs = report.liveness.iter_mut().flat_map(|l| &mut l.specs);
        for spec in specs.filter(|s| s.is_unreached()) {
            spec.hot_in = hot.get(&spec.name).cloned();
            if spec.hot_in.is_some() {
                spec.reason = None;
            } else if let (Some(reason), 1..) = (&mut spec.reason, not_run) {
                reason.push_str(&format!("; {not_run} other test(s) were not run"));
            }
        }
        report.judge_properties_again();
    }
}

/// The results of all runs made with `config`, in the order of the declarations.
pub(crate) fn property_reports(
    config: &RuntimeConfig,
    all_states: bool,
    sm: Option<&SourceMap>,
) -> Vec<PropertyReport> {
    let Some(watch) = &config.properties else {
        return Vec::new();
    };
    let properties = watch.properties();
    let report = |name: &str, kind, span: Span, counts: PropertyCounts, reason, failure| {
        let mut report = PropertyReport {
            name: name.to_string(),
            kind: kind_name(kind).to_string(),
            status: PropertyStatus::NotChecked,
            evaluations: counts.evaluated,
            states_left_out: counts.left_out,
            evaluations_without_some_machine: counts.without_some_machine,
            reason,
            failure,
            reached_by: None,
            checked_by: None,
            needs_other_test: false,
            of_this_test: false,
            span: span_to_json(span, sm),
        };
        let never = match kind {
            PropertyKind::Invariant | PropertyKind::Reachable => {
                "no run got to a state between handlers after the setup"
            }
            PropertyKind::InitCondition | PropertyKind::Axiom => {
                "no run got to the end of the setup"
            }
        };
        if counts.violated {
            report.failure = None;
        }
        let no_value = report.failure.is_some() && kind != PropertyKind::Reachable;
        let found = counts.violated || counts.reached || no_value;
        report.settle(found, all_states, never);
        (span.start, report)
    };
    let checked = (properties.list().iter().enumerate()).map(|(i, p)| {
        let failure = watch.failure(i).map(str::to_string);
        let (at, mut report) = report(&p.name, p.kind, p.span, watch.counts(i), None, failure);
        report.of_this_test = p.of_this_test;
        (at, report)
    });
    let unchecked = (properties.unchecked().iter()).map(|p| {
        let (reason, counts) = (Some(p.reason.clone()), PropertyCounts::default());
        let (at, mut report) = report(&p.name, p.kind, p.span, counts, reason, None);
        report.needs_other_test = p.needs_other_test;
        (at, report)
    });
    let mut all: Vec<_> = checked.chain(unchecked).collect();
    all.sort_by_key(|(start, _)| *start);
    all.into_iter().map(|(_, report)| report).collect()
}

/// What the runs of a check have to evaluate, if it was asked for.
pub(crate) fn properties_for(
    core: Option<&CoreProgram>,
    code: &Code,
    plan_idx: usize,
    invariants: bool,
) -> Option<Arc<Properties>> {
    let core = core.filter(|_| plan_idx < code.plans.len())?;
    Properties::for_test(core, code, plan_idx, invariants).map(Arc::new)
}

/// `config` without the reductions that would hide a state from the invariants, and what the
/// report says about each of them.
pub(crate) fn drop_unsafe_reductions<'a>(
    core: &CoreProgram,
    code: &Code,
    plan_idx: usize,
    config: &'a ExplicitConfig,
) -> (Cow<'a, ExplicitConfig>, Vec<ReductionWithoutEffect>) {
    let mut used = Cow::Borrowed(config);
    let mut dropped = Vec::new();
    let Some(properties) = properties_for(Some(core), code, plan_idx, config.invariants) else {
        return (used, dropped);
    };
    let mut drop = |reduction: &str, reason: &str| {
        dropped.push(ReductionWithoutEffect {
            reduction: reduction.to_string(),
            reason: reason.to_string(),
        });
    };
    if config.enable_dpor && properties.look_at_every_state() {
        used.to_mut().enable_dpor = false;
        drop(
            "dpor",
            "it is switched off with `--invariants`, because it skips states that an `invariant` \
             or a `reachable` has to see",
        );
    }
    if config.enable_scalarset && properties.depends_on_machine_names() {
        used.to_mut().enable_scalarset = false;
        drop(
            "scalarset",
            "it is switched off, because an invariant uses the order of machines, for example \
             with `keys(m)[0]` or in `format`",
        );
    }
    (used, dropped)
}

/// The configuration for runs that repeat a bug. They look only at the property that the bug
/// violates, if any, and do not add to the counts of the check.
pub(crate) fn config_for_replay(
    config: &RuntimeConfig,
    category: BugCategory,
    message: &str,
) -> RuntimeConfig {
    let of_property = matches!(
        category,
        BugCategory::InvariantViolation
            | BugCategory::InitConditionViolation
            | BugCategory::AxiomViolation
    );
    let only = |watch: &Arc<PropertyWatch>| {
        let all = watch.properties();
        PropertyWatch::new(Arc::new(
            all.only(|p| of_property && p.is_named_by(message)),
        ))
    };
    RuntimeConfig {
        properties: config.properties.as_ref().map(only),
        ..config.clone()
    }
}

/// A bug that shows once the paused handlers of a state have finished.
pub(crate) struct LateBug {
    pub category: BugCategory,
    pub error: VmError,
    pub rt: Runtime,
    pub steps: Vec<StepAction>,
}

/// Lets all handlers that are paused in `rt` finish, on a copy, so that the invariants can be
/// evaluated. In a random run some handler is paused nearly all the time.
///
/// Call this after each step, with the machine that took it. Nothing happens unless that machine
/// has just finished a segment.
pub(crate) fn finish_paused_handlers(
    rt: &mut Runtime,
    actor: MachineInstanceId,
    seed: u64,
) -> Option<LateBug> {
    let watch = rt.config().properties.as_ref()?;
    if !watch.properties().look_at_every_state() {
        return None;
    }
    let mut paused = 0;
    for machine in rt.machines_in_a_segment() {
        if machine == actor {
            return None;
        }
        paused += 1;
    }
    if paused == 0 || rt.leaves_out_invariants() {
        return None;
    }

    let mut copy = rt.clone();
    copy.take_coverage();
    let mut steps = Vec::new();
    let late = finish(&mut copy, seed, &mut steps);
    rt.charge_for(&copy, steps.len() * CASES_PER_STEP);
    let (category, error) = late?;
    Some(LateBug {
        category,
        error,
        rt: copy,
        steps,
    })
}

fn finish(
    rt: &mut Runtime,
    seed: u64,
    steps: &mut Vec<StepAction>,
) -> Option<(BugCategory, VmError)> {
    for step in 0..MAX_FINISHING_STEPS {
        let paused: Vec<MachineInstanceId> = rt.machines_in_a_segment().collect();
        if paused.is_empty() {
            return None;
        }
        let mut able = rt.enabled_actions();
        able.retain(|a| paused.contains(&a.actor()));
        if able.is_empty() {
            return None;
        }
        let action = able[(mix64(seed, step as u64) % able.len() as u64) as usize];
        steps.push(action);
        if let Err(error) = rt.step(action) {
            return match classify_vm_error(&error) {
                RunEnd::Bug(category) => Some((category, error)),
                RunEnd::Discarded | RunEnd::Limit(_) => None,
            };
        }
    }
    None
}
