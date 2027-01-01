"""
P 4.0 Checker Error Parser and Analyzer

Parses P 4.0 ``p check --json`` (``CheckReport``) output into structured
checker error, trace analysis, and coverage objects (zero regex scraping).
"""

import json
import logging
import re
from dataclasses import dataclass, field
from enum import Enum
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple, Union

logger = logging.getLogger(__name__)

# Version 2 added the verdict, the limits that were reached and what was explored. Since version 3
# `p check --json` prints the reports of all selected tests in one document; the report of one test
# did not change. The old versions are still read, because old reports stay on disk under
# `.peasyai/last_check/`.
CHECK_REPORT_SCHEMA_VERSIONS = (1, 2, 3)

# Verdicts of a check that found no bug and is no pass either.
INCONCLUSIVE_VERDICTS = ("incomplete", "all_runs_discarded", "no_tests", "invariants_not_checked", "not_reached")


def is_check_report(data: Any) -> bool:
    """Whether ``data`` is the report of one checked test that this module can read."""
    return (
        isinstance(data, dict)
        and data.get("schema_version") in CHECK_REPORT_SCHEMA_VERSIONS
        and "ok" in data
        and "reports" not in data
    )


def check_reports(data: Any) -> List[Dict[str, Any]]:
    """The report of each test in a ``p check --json`` document; empty if it is no such document."""
    if is_check_report(data):
        return [data]
    if isinstance(data, dict) and data.get("schema_version") in CHECK_REPORT_SCHEMA_VERSIONS:
        reports = data.get("reports")
        if isinstance(reports, list) and all(is_check_report(r) for r in reports):
            return reports
    return []


def _properties(data: Dict[str, Any], *statuses: str) -> List[Dict[str, Any]]:
    """What ``p check --invariants`` found out about the declarations with one of these results."""
    return [p for p in data.get("properties") or [] if isinstance(p, dict) and p.get("status") in statuses]


def _name_property(prop: Dict[str, Any]) -> str:
    name = str(prop.get("name"))
    # `axiom 2` stands for an axiom without a name.
    return name if " " in name else f"{str(prop.get('kind')).replace('_', '-')} {name}"


def _hot_specs(data: Dict[str, Any]) -> List[Dict[str, Any]]:
    """The specs with ``hot`` states, each with how often it got into one."""
    return [s for s in (data.get("liveness") or {}).get("specs") or [] if isinstance(s, dict)]


def describe_inconclusive(data: Any) -> Optional[str]:
    """Say why a report is neither a pass nor a bug, or return ``None`` if it is one of these."""
    if not is_check_report(data) or data.get("verdict") not in INCONCLUSIVE_VERDICTS:
        return None
    if data["verdict"] == "all_runs_discarded":
        return (
            "The check is inconclusive: every run was discarded by a false `assume`, "
            "so nothing was checked. Weaken the assumptions of the model."
        )
    if data["verdict"] == "no_tests":
        return "Nothing was checked: the model declares no `test`."
    if data["verdict"] == "invariants_not_checked":
        missing = [
            p for p in _properties(data, "not_checked")
            if p.get("kind") in ("invariant", "reachable") and not p.get("checked_by")
        ]
        names = "; ".join(f"{_name_property(p)}: {p.get('reason')}" for p in missing)
        return f"The check is inconclusive: no bug was found, but some declarations were not checked [{names}]."
    if data["verdict"] == "not_reached":
        missing = [p for p in _properties(data, "not_reached") if not p.get("reached_by")]
        parts = []
        if missing:
            names = "; ".join(f"{_name_property(p)}: {p.get('reason')}" for p in missing)
            parts.append(f"the check got to no state that satisfies some `reachable` declaration [{names}]")
        specs = [s for s in _hot_specs(data) if not s.get("became_hot") and not s.get("hot_in")]
        if specs:
            names = "; ".join(f"{s.get('name')}: {s.get('reason')}" for s in specs)
            parts.append(
                f"some spec never got into a `hot` state, so nothing was checked about liveness [{names}]"
            )
        return f"No bug was found, but {', and '.join(parts)}."
    reached = []
    for hit in data.get("limits") or []:
        text = str(hit.get("limit"))
        if hit.get("bound") is not None:
            text += f" ({hit['bound']})"
        if hit.get("detail"):
            text += f": {hit['detail']}"
        reached.append(text)
    return (
        "The check is inconclusive: no bug was found, but the check stopped at a limit before it "
        f"was finished [{'; '.join(reached) or 'unknown limit'}]. Raise the limit or make the model smaller."
    )


def _name_expected(expected: Dict[str, Any]) -> str:
    return f"{expected.get('kind')} `{expected.get('name')}`"


def describe_missing_violation(data: Any) -> Optional[str]:
    """Say why a test with ``expect violation X;`` failed, or return ``None`` for any other report."""
    if not is_check_report(data) or data.get("verdict") != "expected_bug_not_found":
        return None
    expected = data.get("expected_violation") or {}
    exploration = data.get("exploration") or {}
    if exploration.get("exhaustive"):
        result = "no behaviour of the model shows one"
    else:
        result = f"none of the {data.get('schedules_explored', 0)} schedule(s) showed one"
    text = f"The test expects a violation of {_name_expected(expected)}, but {result}."
    others = [str(bug.get("message")) for bug in expected.get("other_bugs") or []]
    if others:
        text += f" Other bugs on the way [{'; '.join(others)}]."
    return text


def describe_unchecked(data: Any) -> List[str]:
    """What a report says nothing about, whatever its verdict; one sentence for each thing."""
    if not is_check_report(data):
        return []
    notes = [
        f"No event reached spec {name} in any run, so the check says nothing about it."
        for name in data.get("specs_without_events") or []
    ]
    notes.extend(
        f"--{unused.get('reduction')} had no effect: {unused.get('reason')}."
        for unused in data.get("reductions_without_effect") or []
    )
    notes.extend(
        f"{_name_property(p)} was not checked: {p.get('reason')}."
        for p in _properties(data, "not_checked")
        if not p.get("checked_by")
    )
    notes.extend(
        f"{_name_property(p)} was left out in {p['states_left_out']} state(s), because evaluating it there takes too long."
        for p in _properties(data, "held", "not_reached")
        if p.get("states_left_out")
    )
    if data.get("expected_violation"):
        name = _name_expected(data["expected_violation"])
        notes.append(f"The test only looks for a violation of {name}, and says nothing about the rest of the model.")
    ignored = data.get("not_evaluated") or {}
    counts = [
        f"{ignored[key]} `{keyword}`"
        for key, keyword in (
            ("invariants", "invariant"),
            ("init_conditions", "init-condition"),
            ("axioms", "axiom"),
            ("reachables", "reachable"),
        )
        if ignored.get(key)
    ]
    if counts:
        notes.append(f"{', '.join(counts)} declaration(s) were not evaluated; the option `invariants` (`p check --invariants`) does that.")
    return notes


class CheckerErrorCategory(Enum):
    """Categories of PChecker errors."""

    NULL_TARGET = "null_target"
    UNHANDLED_EVENT = "unhandled_event"
    ASSERTION_FAILURE = "assertion_failure"
    DEADLOCK = "deadlock"
    LIVENESS_VIOLATION = "liveness_violation"
    QUEUE_OVERFLOW = "queue_overflow"  # Only in v1 reports; in v2 it is the limit "queue".
    # The next three only come from `p check --invariants`.
    INVARIANT_VIOLATION = "invariant_violation"
    INIT_CONDITION_VIOLATION = "init_condition_violation"
    AXIOM_VIOLATION = "axiom_violation"
    UNKNOWN = "unknown"


_VALID_CATEGORIES = {c.value: c for c in CheckerErrorCategory if c != CheckerErrorCategory.UNKNOWN}


def _split_machine_instance(label: Optional[str]) -> Tuple[Optional[str], Optional[str]]:
    if not label:
        return None, None
    text = str(label).strip()
    if "(" in text and text.endswith(")"):
        name, rest = text.split("(", 1)
        return name.strip() or None, rest[:-1].strip() or None
    return text or None, None


def _strip_namespace(name: Optional[str]) -> Optional[str]:
    if not name:
        return None
    text = str(name).strip()
    return text.split(".")[-1] if "." in text else text


@dataclass
class MachineState:
    """Represents a machine's state at a point in execution."""

    machine_id: str
    machine_type: str
    state: str

    @classmethod
    def from_step(cls, step: Dict[str, Any]) -> Optional["MachineState"]:
        machine, state = step.get("machine"), step.get("state")
        if not machine or not state:
            return None
        m_type, m_id = _split_machine_instance(machine)
        return cls(m_id or "", m_type, _strip_namespace(state) or str(state)) if m_type else None


@dataclass
class EventInfo:
    """Information about an event in the trace."""

    event_name: str
    payload: Optional[str] = None
    sender: Optional[str] = None
    receiver: Optional[str] = None

    @classmethod
    def from_step(cls, step: Dict[str, Any]) -> Optional["EventInfo"]:
        kind = str(step.get("kind", "")).lower()
        event_name = _strip_namespace(step.get("event"))
        if not event_name:
            return None
        payload = str(step["payload"]) if step.get("payload") is not None else None
        if kind == "send":
            return cls(event_name, payload, sender=step.get("machine"), receiver=step.get("target"))
        if kind == "announce":
            return cls(event_name, payload, sender=step.get("machine"), receiver=step.get("target"))
        if kind == "raise":
            machine = step.get("machine")
            return cls(event_name, payload, sender=machine, receiver=machine)
        if kind == "monitor_transition":
            return cls(event_name, payload, sender=None, receiver=step.get("machine"))
        if kind in ("dequeue", "receive", "error"):
            sender = step.get("sender")
            if not sender and kind in ("dequeue", "receive"):
                detail = step.get("detail")
                if isinstance(detail, str) and detail.startswith("from "):
                    sender = detail[len("from "):].strip() or None
            return cls(event_name, payload, sender=sender, receiver=step.get("machine"))
        return None


@dataclass
class SenderInfo:
    """Information about who sent the problematic event."""

    machine_type: Optional[str] = None
    machine_id: Optional[str] = None
    state: Optional[str] = None
    is_test_driver: bool = False
    event_payload: Optional[str] = None
    is_initialization_pattern: bool = False
    semantic_mismatch: Optional[str] = None

    @property
    def machine(self) -> Optional[str]:
        return f"{self.machine_type}({self.machine_id})" if self.machine_type and self.machine_id else self.machine_type


@dataclass
class CascadingImpact:
    """Analysis of which other machines/states would also be affected."""

    unhandled_in: Dict[str, List[str]] = field(default_factory=dict)
    broadcasters: List[str] = field(default_factory=list)
    all_receivers: List[str] = field(default_factory=list)


@dataclass
class CoverageSummary:
    """Structural coverage reported by P 4.0 ``p check --json``."""

    statements_pct: float = 0.0
    branches_pct: float = 0.0
    uncovered_handlers: List[str] = field(default_factory=list)
    uncovered_states: List[str] = field(default_factory=list)

    @classmethod
    def from_dict(cls, data: Optional[Dict[str, Any]]) -> Optional["CoverageSummary"]:
        if not isinstance(data, dict):
            return None
        return cls(
            statements_pct=float(data.get("statements_pct", 0.0) or 0.0),
            branches_pct=float(data.get("branches_pct", 0.0) or 0.0),
            uncovered_handlers=list(data.get("uncovered_handlers") or []),
            uncovered_states=list(data.get("uncovered_states") or []),
        )

    def to_dict(self) -> Dict[str, Any]:
        return {
            "statements_pct": self.statements_pct,
            "branches_pct": self.branches_pct,
            "uncovered_handlers": list(self.uncovered_handlers),
            "uncovered_states": list(self.uncovered_states),
        }


@dataclass
class CheckerError:
    """Parsed P 4.0 PChecker bug report with analysis."""

    category: CheckerErrorCategory
    message: str
    machine_type: Optional[str] = None
    machine_id: Optional[str] = None
    machine_state: Optional[str] = None
    event_name: Optional[str] = None
    target_field: Optional[str] = None
    raw_error_line: Optional[str] = None
    span: Optional[Dict[str, Any]] = None
    shrunk_steps: Optional[int] = None
    original_steps: Optional[int] = None
    full_trace_path: Optional[str] = None
    root_cause: Optional[str] = None
    affected_machines: List[str] = field(default_factory=list)
    suggested_fixes: List[str] = field(default_factory=list)
    sender_info: Optional[SenderInfo] = None
    cascading_impact: Optional[CascadingImpact] = None
    is_test_driver_bug: bool = False
    requires_new_event: bool = False
    requires_multi_file_fix: bool = False

    @property
    def machine(self) -> Optional[str]:
        return f"{self.machine_type}({self.machine_id})" if self.machine_type and self.machine_id else self.machine_type


@dataclass
class TraceAnalysis:
    """Complete analysis of a P 4.0 PChecker trace."""

    error: CheckerError
    execution_steps: int
    machines_involved: Dict[str, List[str]]
    events_sent: List[EventInfo]
    last_actions: List[str]
    coverage: Optional[CoverageSummary] = None
    shrunk_trace_summary: List[Dict[str, Any]] = field(default_factory=list)

    def get_summary(self) -> str:
        lines = [
            "## PChecker Error Analysis",
            "",
            f"**Error Category:** {self.error.category.value}",
            f"**Error Message:** {self.error.message}",
        ]
        if self.error.machine:
            lines.append(f"**Affected Machine:** {self.error.machine} in state '{self.error.machine_state}'")
        if self.error.sender_info:
            lines.append(f"**Sender:** {self.error.sender_info.machine or 'unknown'}")
        if self.error.root_cause:
            lines.extend(["", "### Root Cause Analysis", self.error.root_cause])
        if self.error.suggested_fixes:
            lines.extend(["", "### Suggested Fixes", *[f"{i}. {f}" for i, f in enumerate(self.error.suggested_fixes, 1)]])
        if self.last_actions:
            lines.extend(["", "### Last Actions Before Error", *[f"  - {a}" for a in self.last_actions[-5:]]])
        return "\n".join(lines)


@dataclass
class CheckReport:
    """Structured representation of a P 4.0 ``CheckReport`` JSON payload (v3, or an old v1 or v2)."""

    schema_version: int
    ok: bool
    test_case: str
    mode: str = "bugfinding"
    # The message buffer of machines that do not declare one: "queue", "perSender" or "bag".
    default_buffer: str = "queue"
    schedules_explored: int = 0
    bugs_found: int = 0
    lints: List[Dict[str, Any]] = field(default_factory=list)
    bug: Optional[CheckerError] = None
    analysis: Optional[TraceAnalysis] = None
    coverage: Optional[CoverageSummary] = None
    scenarios: Optional[Any] = None
    # "pass", "bug", "incomplete", "all_runs_discarded", "invariants_not_checked", "not_reached",
    # "expected_bug_not_found", "not_run" or "no_tests".
    verdict: str = ""
    limits: List[Dict[str, Any]] = field(default_factory=list)
    exploration: Dict[str, Any] = field(default_factory=dict)
    liveness: Optional[Dict[str, Any]] = None
    replay: Optional[str] = None
    # For a test with `expect violation X;`: `name` and `kind` of what it expects to fail, and the
    # `other_bugs` that the check came across. If it was found, `ok` is true and `bug` describes it.
    expected_violation: Optional[Dict[str, Any]] = None
    # With `--invariants`: the result for each `invariant`, `init`, `axiom` and `reachable`, and
    # how often it was evaluated. Without it: the result for each `reachable` inside the test, and
    # for the invariant that the test expects to fail.
    properties: List[Dict[str, Any]] = field(default_factory=list)
    # What the report says nothing about, in words.
    unchecked: List[str] = field(default_factory=list)

    @property
    def inconclusive(self) -> bool:
        """No bug was found, but the check is no pass either."""
        return self.verdict in INCONCLUSIVE_VERDICTS

    def to_dict(self) -> Dict[str, Any]:
        return {
            "schema_version": self.schema_version,
            "ok": self.ok,
            "verdict": self.verdict,
            "test_case": self.test_case,
            "mode": self.mode,
            "default_buffer": self.default_buffer,
            "limits": self.limits,
            "exploration": self.exploration,
            "liveness": self.liveness,
            "expected_violation": self.expected_violation,
            "properties": self.properties,
            "unchecked": self.unchecked,
            "schedules_explored": self.schedules_explored,
            "bugs_found": self.bugs_found,
            "lints": self.lints,
            "coverage": self.coverage.to_dict() if self.coverage else None,
            "scenarios": self.scenarios,
        }


def _format_step_action(step: Dict[str, Any]) -> str:
    parts = [f"[{step.get('step', '?')}] {step.get('kind', 'step')}"]
    for key, fmt in (("machine", "{}"), ("state", "state={}"), ("event", "event={}"), ("target", "-> {}"), ("detail", "({})")):
        if step.get(key):
            parts.append(fmt.format(step[key]))
    return " ".join(parts)


class PCheckerErrorParser:
    """Parses P 4.0 ``CheckReport`` JSON reports into structured error & trace objects."""

    @staticmethod
    def _decode_json(payload: Union[str, Dict[str, Any]]) -> Optional[Dict[str, Any]]:
        data: Any = payload
        if isinstance(payload, str) and payload.strip().startswith("{"):
            try:
                data = json.loads(payload)
            except json.JSONDecodeError:
                return None
        if not isinstance(data, dict):
            return None
        reports = check_reports(data)
        return reports[0] if len(reports) == 1 else data

    @staticmethod
    def _is_test_driver_machine(machine_type: Optional[str], project_files: Dict[str, str]) -> bool:
        if not machine_type:
            return False
        for filepath, content in project_files.items():
            folders = Path(filepath).parts[:-1]
            in_tests = "test" in folders or "PTst" in folders
            if in_tests and re.search(rf"\bmachine\s+{re.escape(machine_type)}\b", content):
                return True
        lower = machine_type.lower()
        return lower.startswith(("scenario", "test")) or "testdriver" in lower or "testharness" in lower or lower.endswith("_test")

    @classmethod
    def _build_error_from_bug(cls, bug: Dict[str, Any], project_files: Optional[Dict[str, str]] = None) -> CheckerError:
        category = _VALID_CATEGORIES.get(str(bug.get("category", "unknown")).strip().lower(), CheckerErrorCategory.UNKNOWN)
        message = str(bug.get("message", "")).strip() or f"PChecker reported {category.value}"
        m_type, m_id = _split_machine_instance(bug.get("failing_machine"))
        sender_info: Optional[SenderInfo] = None
        if bug.get("sender"):
            s_type, s_id = _split_machine_instance(bug.get("sender"))
            sender_info = SenderInfo(s_type, s_id, is_test_driver=cls._is_test_driver_machine(s_type, project_files or {}))

        error = CheckerError(
            category=category,
            message=message,
            machine_type=m_type,
            machine_id=m_id,
            machine_state=_strip_namespace(bug.get("state")),
            event_name=_strip_namespace(bug.get("event")),
            raw_error_line=message,
            span=bug.get("span") if isinstance(bug.get("span"), dict) else None,
            shrunk_steps=bug.get("shrunk_steps"),
            original_steps=bug.get("original_steps"),
            full_trace_path=bug.get("full_trace_path"),
            sender_info=sender_info,
            is_test_driver_bug=bool(sender_info and sender_info.is_test_driver),
        )
        cls._populate_guidance(error)
        return error

    @staticmethod
    def _populate_guidance(error: CheckerError) -> None:
        m = error.machine_type or "unknown"
        ev = error.event_name or "eEvent"
        st = error.machine_state or "unknown"
        guidance = {
            CheckerErrorCategory.NULL_TARGET: (
                f"Machine '{m}' tried to send event '{ev}' to a null machine reference in state '{st}'.",
                [
                    "Ensure all machine references are initialized before sending events",
                    "Add configuration events to wire machines together at startup",
                ],
            ),
            CheckerErrorCategory.UNHANDLED_EVENT: (
                f"Machine '{m}' received event '{ev}' in state '{st}' with no handler.",
                [
                    f"Add 'on {ev} do Handle{ev};' to state '{st}'",
                    f"Add 'ignore {ev};' if this event should be silently dropped",
                    f"Add 'defer {ev};' if this event should be handled later",
                ],
            ),
            CheckerErrorCategory.ASSERTION_FAILURE: (
                f"An assertion failed during model checking: {error.message}",
                ["Review the failing assertion condition and inspect the shrunk trace summary"],
            ),
            CheckerErrorCategory.DEADLOCK: (
                "The system reached a deadlock where no machine can make progress.",
                ["Check for circular waits and ensure all expected initialization events are sent"],
            ),
            CheckerErrorCategory.LIVENESS_VIOLATION: (
                f"A liveness monitor remained in a hot state without making progress: {error.message}",
                ["Ensure the protocol eventually transitions the liveness monitor out of its hot state"],
            ),
            CheckerErrorCategory.QUEUE_OVERFLOW: (
                f"A machine's event queue exceeded its configured bound: {error.message}",
                ["Bound event production or add backpressure/acknowledgments between sender and receiver"],
            ),
            CheckerErrorCategory.INVARIANT_VIOLATION: (
                f"A state between two handlers breaks an invariant of the model: {error.message}",
                [
                    "If the model is right, weaken the invariant so that this state satisfies it",
                    "If the state is wrong, use the shrunk trace summary to find the handler that leads to it",
                ],
            ),
            CheckerErrorCategory.INIT_CONDITION_VIOLATION: (
                f"This test does not start as the proof assumes, so the proof does not cover it: {error.message}",
                ["Set the system up as the `init` condition says, or change the condition and prove the model again"],
            ),
            CheckerErrorCategory.AXIOM_VIOLATION: (
                f"This test breaks an axiom that the proof assumes, so the proof does not cover it: {error.message}",
                ["Change the test so that the axiom is true in it, or change the axiom and prove the model again"],
            ),
        }
        if error.category in guidance:
            error.root_cause, error.suggested_fixes = guidance[error.category]

    def parse_report(self, report: Union[str, Dict[str, Any]], project_files: Optional[Dict[str, str]] = None) -> CheckReport:
        """Parse the P 4.0 ``CheckReport`` of one test from a JSON string or dict.

        Use ``check_reports`` first to split a document that holds the reports of several tests.
        """
        data = self._decode_json(report)
        if data is None or not is_check_report(data):
            raise ValueError("Input is not the P 4.0 CheckReport JSON (v1 to v3) of one test")

        coverage = CoverageSummary.from_dict(data.get("coverage"))
        bug_dict = data.get("bug")
        bug_error: Optional[CheckerError] = None
        analysis: Optional[TraceAnalysis] = None

        if isinstance(bug_dict, dict):
            bug_error = self._build_error_from_bug(bug_dict, project_files)
            summary_steps = [s for s in (bug_dict.get("shrunk_trace_summary") or []) if isinstance(s, dict)]
            machines: Dict[str, List[str]] = {}
            events: List[EventInfo] = []
            actions: List[str] = []

            for step in summary_steps:
                ms = MachineState.from_step(step)
                if ms and ms.state not in machines.setdefault(ms.machine_type, []):
                    machines[ms.machine_type].append(ms.state)
                ev = EventInfo.from_step(step)
                if ev:
                    events.append(ev)
                actions.append(_format_step_action(step))

            if bug_error.machine_type:
                states = machines.setdefault(bug_error.machine_type, [])
                if bug_error.machine_state and bug_error.machine_state not in states:
                    states.append(bug_error.machine_state)

            bug_error.affected_machines = list(machines.keys())
            steps_count = int(bug_error.shrunk_steps) if bug_error.shrunk_steps is not None else len(summary_steps)
            analysis = TraceAnalysis(
                error=bug_error,
                execution_steps=steps_count,
                machines_involved=machines,
                events_sent=events,
                last_actions=actions[-10:],
                coverage=coverage,
                shrunk_trace_summary=summary_steps,
            )

        return CheckReport(
            schema_version=int(data["schema_version"]),
            ok=bool(data["ok"]),
            test_case=str(data.get("test_case", "")),
            mode=str(data.get("mode", "bugfinding")),
            default_buffer=str(data.get("default_buffer", "queue")),
            schedules_explored=int(data.get("schedules_explored", 0) or 0),
            bugs_found=int(data.get("bugs_found", 0) or 0),
            lints=list(data.get("lints") or []),
            bug=bug_error,
            analysis=analysis,
            coverage=coverage,
            scenarios=data.get("scenarios"),
            verdict=str(data.get("verdict") or ("pass" if data["ok"] else "bug" if bug_error else "not_run")),
            limits=[hit for hit in (data.get("limits") or []) if isinstance(hit, dict)],
            exploration=dict(data.get("exploration") or {}),
            liveness=data.get("liveness"),
            replay=data.get("replay"),
            expected_violation=data.get("expected_violation"),
            properties=[p for p in (data.get("properties") or []) if isinstance(p, dict)],
            unchecked=describe_unchecked(data),
        )

    @staticmethod
    def _no_bug(data: Dict[str, Any]) -> CheckerError:
        return CheckerError(
            CheckerErrorCategory.UNKNOWN,
            describe_inconclusive(data) or describe_missing_violation(data) or "No bug reported in CheckReport",
        )

    @classmethod
    def _build_error_from_lints(cls, lints: List[Any]) -> CheckerError:
        """Synthesize a structured CheckerError from blocking P 4.0 CheckReport lints."""
        dict_lints = [l for l in lints if isinstance(l, dict)]
        if not dict_lints:
            msg = "; ".join(str(l).strip() for l in lints if str(l).strip()) or "Blocking lint failure reported in CheckReport"
            return CheckerError(
                category=CheckerErrorCategory.UNKNOWN,
                message=msg,
                raw_error_line=msg,
                root_cause=msg,
            )

        primary = next(
            (l for l in dict_lints if str(l.get("severity", "")).lower() == "error"),
            dict_lints[0],
        )

        def _fmt_lint(lint: Dict[str, Any]) -> str:
            code = str(lint.get("code") or "").strip()
            msg = str(lint.get("message") or "").strip()
            span = lint.get("span") if isinstance(lint.get("span"), dict) else None
            file_part = str(span.get("file")) if (span and span.get("file")) else (str(lint.get("file")) if lint.get("file") else "")
            line_part = span.get("line") if (span and span.get("line") is not None) else lint.get("line")
            loc = ""
            if file_part:
                loc = f" ({file_part}:{line_part})" if line_part is not None else f" ({file_part})"
            prefix = f"[{code}] " if code else ""
            return f"{prefix}{msg}{loc}".strip()

        formatted = [s for s in (_fmt_lint(l) for l in dict_lints) if s]
        combined_msg = "; ".join(formatted) if formatted else "Blocking lint failure reported in CheckReport"

        primary_span = primary.get("span") if isinstance(primary.get("span"), dict) else None
        if primary_span is None and primary.get("file"):
            primary_span = {
                "file": primary.get("file"),
                "line": primary.get("line"),
                "col": primary.get("col") or primary.get("column"),
            }

        suggested_fixes: List[str] = []
        for lint in dict_lints:
            help_text = lint.get("help") or lint.get("suggestion")
            if help_text and str(help_text).strip():
                suggested_fixes.append(str(help_text).strip())
        if not suggested_fixes:
            suggested_fixes.append("Resolve the blocking model-quality lint diagnostics reported by P 4.0.")

        return CheckerError(
            category=CheckerErrorCategory.UNKNOWN,
            message=combined_msg,
            raw_error_line=formatted[0] if formatted else combined_msg,
            span=primary_span,
            root_cause=f"Model check blocked by static lint diagnostic(s): {combined_msg}",
            suggested_fixes=suggested_fixes,
        )

    def parse(self, trace_or_report: Union[str, Dict[str, Any]]) -> CheckerError:
        """Parse a P 4.0 ``CheckReport`` JSON payload (or bug dict) into a ``CheckerError``."""
        data = self._decode_json(trace_or_report)
        if data is not None:
            if is_check_report(data):
                parsed = self.parse_report(data)
                if parsed.bug is not None:
                    return parsed.bug
                if not parsed.ok and parsed.lints:
                    return self._build_error_from_lints(parsed.lints)
                return self._no_bug(data)
            if "category" in data and "message" in data:
                return self._build_error_from_bug(data)
        raw = str(trace_or_report).strip() if trace_or_report else ""
        return CheckerError(
            CheckerErrorCategory.UNKNOWN,
            raw or "Could not identify error from checker output",
            raw_error_line=raw.splitlines()[-1] if raw else None,
        )

    def analyze(self, trace_or_report: Union[str, Dict[str, Any]], project_files: Optional[Dict[str, str]] = None) -> TraceAnalysis:
        """Perform full analysis of a P 4.0 ``CheckReport`` payload."""
        data = self._decode_json(trace_or_report)
        if data is not None and is_check_report(data):
            parsed = self.parse_report(data, project_files=project_files)
            if parsed.analysis is not None:
                return parsed.analysis
            if not parsed.ok and parsed.lints:
                lint_err = self._build_error_from_lints(parsed.lints)
                return TraceAnalysis(
                    lint_err,
                    0,
                    {},
                    [],
                    [lint_err.message],
                    coverage=parsed.coverage,
                )
            return TraceAnalysis(
                self._no_bug(data),
                0, {}, [], [], coverage=parsed.coverage,
            )
        return TraceAnalysis(self.parse(trace_or_report), 0, {}, [], [])


def parse_check_report(report: Union[str, Dict[str, Any]], project_files: Optional[Dict[str, str]] = None) -> CheckReport:
    """Parse a P 4.0 ``CheckReport`` JSON string or dict into ``CheckReport``."""
    return PCheckerErrorParser().parse_report(report, project_files=project_files)
