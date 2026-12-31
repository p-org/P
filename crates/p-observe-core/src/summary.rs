//! Turns what the monitors of a run saw into its [`ObserveReport`].
//!
//! The run passes only if every line of the log was understood, the log determines the order of the
//! events that each spec observes, and every spec held. It shows a violation only if the log leaves
//! no doubt about it. Everything in between is inconclusive.

use std::sync::atomic::Ordering;

use crate::engine::{ObserveEngineConfig, Outcome, RunState, Violation, WorkerResult};
use crate::log::{LogProblem, ProblemKind, Problems};
use crate::{
    Monitor, MonitorError, MonitorVerdict, OBSERVE_SCHEMA_VERSION, ObserveReport, ObserveVerdict,
};

/// `whole_log` is the worker whose monitors saw every event. It is missing if the run was only per
/// key, and `each_key` leaves out events without a key if it is there.
pub(crate) fn report(
    monitors: &[Box<dyn Monitor>],
    config: &ObserveEngineConfig,
    state: &RunState,
    whole_log: Option<WorkerResult>,
    each_key: Vec<WorkerResult>,
) -> ObserveReport {
    let mut found = Findings {
        stopped: config.fail_fast && state.stopped(),
        ..Findings::default()
    };
    let unreadable = std::mem::take(&mut state.unreadable.lock().unwrap().problems);
    found.problems.merge(unreadable);

    // Only the workers that saw all events count them and say what is wrong with them.
    let compare = whole_log.is_some();
    let mut events_processed = 0;
    let mut duplicates_dropped = 0;
    let mut partitions = 0;
    let mut in_whole_log = Vec::new();
    let mut in_keys = Vec::new();
    for (saw_all, result) in (whole_log.into_iter().map(|r| (true, r)))
        .chain(each_key.into_iter().map(|r| (!compare, r)))
    {
        if saw_all {
            events_processed += result.events_processed;
            duplicates_dropped += result.duplicates;
            found.problems.merge(result.problems);
        }
        if saw_all && compare {
            found.has_unkeyed = result.has_unkeyed;
            partitions += usize::from(result.has_unkeyed);
            in_whole_log = result.outcomes;
        } else {
            partitions += result.partitions;
            in_keys.extend(result.outcomes);
        }
    }

    let mut specs_observed = 0;
    let mut in_whole_log = in_whole_log.into_iter();
    for (number, monitor) in monitors.iter().enumerate() {
        let (keys, others) = in_keys.into_iter().partition(|o| o.monitor == number);
        in_keys = others;
        let observed = found.add_monitor(monitor.name(), in_whole_log.next(), keys);
        if !monitor.is_scenario() {
            specs_observed += observed;
            if observed == 0 && !found.stopped {
                found.notes.push(format!(
                    "{} saw none of the events that it observes",
                    monitor.name()
                ));
            }
        }
    }

    let has_specs = monitors.iter().any(|m| !m.is_scenario());
    let nothing_checked = if events_processed == 0 {
        Some("the log has no events that could be checked".to_string())
    } else if has_specs && specs_observed == 0 {
        Some(format!(
            "no selected spec observes any of the {events_processed} event(s) in the log"
        ))
    } else {
        None
    };
    if let Some(message) = nothing_checked.filter(|_| !found.stopped) {
        let problem = LogProblem::new(ProblemKind::NothingChecked, message);
        found.problems.add("", problem);
    }
    if duplicates_dropped > 0 {
        found.notes.push(format!(
            "{duplicates_dropped} event(s) dropped because they were delivered before: \
             timestamp_ns, seq, source and all else are equal"
        ));
    }
    let not_events = state.not_events.load(Ordering::Relaxed);
    if not_events > 0 {
        found.notes.push(format!(
            "{not_events} OpenTelemetry record(s) without a p.event skipped"
        ));
    }
    let ignored_fields = std::mem::take(&mut *state.ignored_fields.lock().unwrap());
    if !ignored_fields.is_empty() {
        let names: Vec<String> = ignored_fields.iter().map(|f| format!("`{f}`")).collect();
        found.notes.push(format!(
            "fields that are not part of an event record were ignored: {}",
            names.join(", ")
        ));
    }
    if !compare && partitions > 1 {
        found.notes.push(format!(
            "each of the {partitions} keys was checked on its own (--per-key): a violation that \
             takes the events of two keys would not show"
        ));
    }

    let Findings {
        mut errors,
        mut unconfirmed,
        problems,
        mut verdicts,
        notes,
        ..
    } = found;
    for list in [&mut errors, &mut unconfirmed] {
        list.sort_by(|a, b| {
            (&a.partition, a.event_index, &a.monitor).cmp(&(
                &b.partition,
                b.event_index,
                &b.monitor,
            ))
        });
    }
    verdicts.sort_by(|a, b| verdict_sort_key(a).cmp(&verdict_sort_key(b)));
    let problems = problems.into_vec();
    let verdict = if !errors.is_empty() {
        ObserveVerdict::Violation
    } else if !problems.is_empty() || !unconfirmed.is_empty() {
        ObserveVerdict::Inconclusive
    } else {
        ObserveVerdict::Pass
    };
    ObserveReport {
        schema_version: OBSERVE_SCHEMA_VERSION,
        verdict,
        ok: verdict == ObserveVerdict::Pass,
        events_processed,
        duplicates_dropped,
        partitions,
        monitors: monitors.iter().map(|m| m.name().to_string()).collect(),
        errors,
        unconfirmed,
        problems,
        verdicts,
        notes,
    }
}

#[derive(Default)]
struct Findings {
    /// `fail_fast` stopped the run, so what is missing at its end says nothing.
    stopped: bool,
    /// Some events have no key, and only the monitors of the whole log saw them.
    has_unkeyed: bool,
    errors: Vec<MonitorError>,
    unconfirmed: Vec<MonitorError>,
    problems: Problems,
    verdicts: Vec<MonitorVerdict>,
    notes: Vec<String>,
}

impl Findings {
    /// Adds the results of one monitor, and returns how many events it observed.
    fn add_monitor(&mut self, name: &str, whole_log: Option<Outcome>, keys: Vec<Outcome>) -> usize {
        self.add_verdicts(name, whole_log.as_ref(), &keys);

        let count = |unkeyed: bool| -> usize {
            let keys = keys.iter().filter(|o| o.partition.is_none() == unkeyed);
            keys.map(|o| o.observed).sum()
        };
        let keyed = count(false);
        let unkeyed = whole_log
            .as_ref()
            .map_or_else(|| count(true), |o| o.observed.saturating_sub(keyed));
        let missing = if keyed > 0 && unkeyed > 0 {
            format!("; {unkeyed} of the events that it observes have no key, and {keyed} have one")
        } else {
            String::new()
        };
        let in_keys = keys.into_iter().filter_map(|o| o.violation);

        if let Some(whole_log) = whole_log {
            let in_keys = in_keys.collect();
            self.compare(name, whole_log.violation, in_keys, keyed, &missing);
        } else {
            if !missing.is_empty() {
                let message = format!("{name} was checked separately for each key{missing}");
                self.add_problem(name, ProblemKind::MissingKey, message);
            }
            for violation in in_keys {
                self.add_violation(violation, missing.is_empty());
            }
        }
        keyed + unkeyed
    }

    /// Adds the violations of one monitor, given what its instance for the whole log says and what
    /// its instances for the keys say, which saw `keyed` events.
    ///
    /// The first is what the spec means in a model. The key is a claim that the others say the
    /// same, so where they differ either the key is wrong or the spec is meant for one key.
    fn compare(
        &mut self,
        name: &str,
        in_whole_log: Option<Violation>,
        in_keys: Vec<Violation>,
        keyed: usize,
        missing: &str,
    ) {
        let index = in_whole_log.as_ref().map(|v| v.error.event_index);
        let is_same = |v: &Violation| Some(v.error.event_index) == index;
        let agree = in_keys.iter().any(is_same);
        let differ = match &in_whole_log {
            Some(v) => !agree && keyed > 0 && v.event.is_some(),
            None => !in_keys.is_empty(),
        };
        if differ && !self.stopped {
            let (holds, fails, violation) = match (&in_whole_log, in_keys.first()) {
                (Some(v), None) => ("for each key on its own", "for the whole log", v),
                (Some(v), Some(_)) => ("up to there for each key", "for the whole log", v),
                (None, Some(v)) => ("for the whole log", "for a key on its own", v),
                (None, None) => unreachable!("there is no violation to differ about"),
            };
            let at = match &violation.event {
                Some(event) => event.to_string(),
                None => "its start state".to_string(),
            };
            let message = format!(
                "{name} fails {fails} at {at} but holds {holds}: either the key separates events \
                 that belong together, or the spec is meant to have one instance per key \
                 (--per-key){missing}"
            );
            let mut problem = LogProblem::new(ProblemKind::KeyChangesResult, message);
            if let Some(event) = &violation.event {
                problem = problem.at(event);
            }
            self.problems.add(name, problem.of_monitor(name));
        }
        if let Some(violation) = in_whole_log
            && !agree
        {
            self.add_violation(violation, !differ || !in_keys.is_empty());
        }
        for violation in in_keys {
            let confirmed = Some(violation.error.event_index) == index;
            self.add_violation(violation, confirmed);
        }
    }

    fn add_violation(&mut self, violation: Violation, confirmed: bool) {
        if violation.certain && confirmed {
            self.errors.push(violation.error);
        } else {
            self.unconfirmed.push(violation.error);
        }
    }

    /// Adds how the monitor ended. The instance for the whole log stands for the events without a
    /// key; otherwise it only counts if it is hot and no key is.
    fn add_verdicts(&mut self, name: &str, whole_log: Option<&Outcome>, keys: &[Outcome]) {
        let is_hot = |v: &&MonitorVerdict| matches!(v, MonitorVerdict::HotAtEnd { .. });
        let mut verdicts: Vec<&MonitorVerdict> = keys.iter().flat_map(|o| &o.verdicts).collect();
        let any_key_hot = verdicts.iter().any(is_hot);
        for verdict in whole_log.iter().flat_map(|o| &o.verdicts) {
            if self.has_unkeyed || keys.is_empty() || (is_hot(&verdict) && !any_key_hot) {
                verdicts.push(verdict);
            }
        }
        for verdict in &verdicts {
            if let MonitorVerdict::HotAtEnd { state, .. } = verdict {
                let message = format!(
                    "{name} was in the hot state '{state}' when the log ended: what it waits for \
                     is missing, or comes after the end of the log"
                );
                self.add_problem(name, ProblemKind::HotAtEnd, message);
            }
        }
        self.verdicts.extend(verdicts.into_iter().cloned());
    }

    fn add_problem(&mut self, name: &str, kind: ProblemKind, message: String) {
        let problem = LogProblem::new(kind, message).of_monitor(name);
        self.problems.add(name, problem);
    }
}

fn verdict_sort_key(v: &MonitorVerdict) -> (Option<&str>, &str, &str) {
    match v {
        MonitorVerdict::Ok { monitor, state } => (None, monitor.as_str(), state.as_str()),
        MonitorVerdict::HotAtEnd {
            monitor,
            state,
            partition,
        }
        | MonitorVerdict::ScenarioSatisfied {
            monitor,
            state,
            partition,
        }
        | MonitorVerdict::ScenarioUnsatisfied {
            monitor,
            state,
            partition,
        } => (partition.as_deref(), monitor.as_str(), state.as_str()),
    }
}
