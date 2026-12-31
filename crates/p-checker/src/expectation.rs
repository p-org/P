//! Tests with `expect violation X;`: which bug is the expected one, and what else was found.
//!
//! Another bug ends its run, but not the search. Only a failed `assert` in the spec, a spec that
//! stays hot, or an invariant that is false counts. A missing map key in the spec, for example, is
//! a mistake in the spec and not what the test is there to show.

use p_ir::Expected;
use p_ir::p_sema::Temperature;
use p_vm::code::Code;
use p_vm::property::PropertyKind;
use p_vm::runtime::Runtime;
use p_vm::{MachineInstanceId, VmError};
use serde::{Deserialize, Serialize};

use crate::report::BugCategory;

/// How many different other bugs a report lists.
const MAX_OTHER_BUGS: usize = 5;

/// A bug that the test does not expect.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtherBug {
    pub category: BugCategory,
    pub message: String,
}

/// The first few different ones, each with the schedule that showed it first.
#[derive(Debug, Clone, Default)]
pub struct OtherBugs {
    found: Vec<(usize, OtherBug)>,
}

impl OtherBugs {
    pub(crate) fn add(&mut self, schedule: usize, category: BugCategory, message: String) {
        let bug = OtherBug { category, message };
        match self.found.iter_mut().find(|(_, known)| *known == bug) {
            Some((first, _)) => *first = schedule.min(*first),
            None => self.found.push((schedule, bug)),
        }
        // Workers keep the first ones of theirs, so together they have the first ones of all.
        self.found.sort_by_key(|(first, _)| *first);
        self.found.truncate(MAX_OTHER_BUGS);
    }

    pub(crate) fn merge(&mut self, other: Self) {
        for (schedule, bug) in other.found {
            self.add(schedule, bug.category, bug.message);
        }
    }

    /// Those that showed up before `schedule`. What other workers found after it depends on how
    /// fast they were.
    pub(crate) fn before(&mut self, schedule: usize) {
        self.found.retain(|(first, _)| *first < schedule);
    }

    pub(crate) fn into_list(self) -> Vec<OtherBug> {
        self.found.into_iter().map(|(_, bug)| bug).collect()
    }
}

/// What the test at `plan_idx` expects.
pub(crate) fn expected(code: &Code, plan_idx: usize) -> Option<&Expected> {
    code.plans.get(plan_idx)?.expect.as_ref()
}

/// Whether `machine` is an instance of the spec that `expected` names.
pub(crate) fn is_instance(expected: &Expected, rt: &Runtime, machine: MachineInstanceId) -> bool {
    let Expected::Spec(spec, _) = expected else {
        return false;
    };
    (rt.monitors().iter()).any(|m| m.id == machine && m.machine_id == spec.0)
}

/// Whether the failed step `error` of `rt` shows the violation. Everything does if none is
/// expected.
pub(crate) fn is_wanted(expected: Option<&Expected>, rt: Option<&Runtime>, err: &VmError) -> bool {
    match (expected, err) {
        (None, _) => true,
        (Some(Expected::Invariant(name)), VmError::PropertyViolated(v)) => {
            v.kind == PropertyKind::Invariant && v.name == name.as_str() && v.failure.is_none()
        }
        (Some(expected), VmError::AssertionFailed { machine, .. }) => {
            rt.is_some_and(|rt| is_instance(expected, rt, *machine))
        }
        _ => false,
    }
}

/// The same for a run that ends in `rt` with some spec hot or with a deadlock.
pub(crate) fn is_wanted_at_end(expected: Option<&Expected>, rt: &Runtime) -> bool {
    expected.is_none_or(|expected| {
        (rt.spec_monitor_temperatures().into_iter())
            .any(|(m, temp)| temp == Temperature::Hot && is_instance(expected, rt, m))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bugs(found: &[(usize, &str)]) -> OtherBugs {
        let mut bugs = OtherBugs::default();
        for (schedule, message) in found {
            bugs.add(*schedule, BugCategory::Deadlock, message.to_string());
        }
        bugs
    }

    fn messages(bugs: OtherBugs) -> Vec<String> {
        bugs.into_list().into_iter().map(|b| b.message).collect()
    }

    /// Two workers together list the same bugs as one, whatever comes first.
    #[test]
    fn workers_list_the_first_bugs_of_all() {
        let (one, two) = (
            [(9, "a"), (1, "b"), (7, "c")],
            [(2, "a"), (8, "d"), (3, "e"), (4, "f")],
        );
        let mut all = bugs(&one);
        all.merge(bugs(&two));
        let mut other_way = bugs(&two);
        other_way.merge(bugs(&one));
        assert_eq!(messages(all), ["b", "a", "e", "f", "c"]);
        assert_eq!(messages(other_way), ["b", "a", "e", "f", "c"]);
        assert_eq!(
            messages(bugs(&[one, [(2, "a"), (8, "d"), (3, "e")]].concat())),
            ["b", "a", "e", "c", "d"]
        );
    }

    /// A worker may be far ahead when another one finds the expected violation.
    #[test]
    fn only_bugs_before_the_expected_one_are_listed() {
        let mut found = bugs(&[(1, "a"), (4, "b"), (5, "c"), (6, "d")]);
        found.before(5);
        assert_eq!(messages(found), ["a", "b"]);
    }
}
