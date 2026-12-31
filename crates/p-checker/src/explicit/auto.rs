//! Auto hybrid handoff (exhaustive -> BugFinding) and bytecode mutation testing (Specialist `W3-A1`).
//!
//! - [`run_auto`] / [`run_auto_with_reduction`]: runs bounded exhaustive exploration via
//!   [`ExplicitEngine`] first; if exhaustive completes or discovers a counterexample, returns
//!   immediately (`handed_off_to_bugfinding = false`); if the state/depth/memory/time budget
//!   is reached without finding a bug, seamlessly hands off to [`BugFindingEngine`] cycling an
//!   adaptive multi-arm portfolio (`Pct(3)`, `Pos`, `Random`).
//! - [`run_mutation_check`]: pure bytecode-level mutation testing (`FlipBranch`, `DropSend`,
//!   `InvertCompare`) measuring how strongly a protocol's safety/liveness specifications kill
//!   injected implementation faults.

use std::sync::Arc;
use std::time::{Duration, Instant};

use p_ir::CoreProgram;
use p_span::{FileId, SourceMap};
use p_vm::ForeignRegistry;
use p_vm::code::{Code, Instr};
use serde::{Deserialize, Serialize};

use crate::bugfinding::prng::mix64;
use crate::bugfinding::{BugFindingEngine, CheckConfig, CheckOutcome, Strategy, plan_has_hot_spec};
use crate::explicit::engine::{
    ExplicitEngine, check_blocking_lints_early, configured_bound, dpor_obstacle,
};
use crate::explicit::{ExplicitConfig, ExplicitMode, ExplicitOutcome, NoReduction, Reduction};
use crate::limits::LimitKind;
use crate::properties::add_reports;
use crate::quality::coverage::CoverageAggregator;
use crate::report::{CheckReport, Exploration, Verdict};

/// Default schedules per portfolio arm when `Auto` hands off to `BugFindingEngine`
/// and no explicit schedule count was specified.
const AUTO_HANDOFF_ARM_SCHEDULES: usize = 34;

/// Runs hybrid `Auto` mode with the default identity [`NoReduction`].
pub fn run_auto(
    core: &CoreProgram,
    code: Arc<Code>,
    plan_idx: usize,
    registry: Arc<ForeignRegistry>,
    config: &ExplicitConfig,
) -> ExplicitOutcome {
    run_auto_with_context(core, code, plan_idx, registry, None, config)
}

/// Runs hybrid `Auto` mode with the default identity [`NoReduction`] and optional [`SourceMap`].
pub fn run_auto_with_context(
    core: &CoreProgram,
    code: Arc<Code>,
    plan_idx: usize,
    registry: Arc<ForeignRegistry>,
    sm: Option<&SourceMap>,
    config: &ExplicitConfig,
) -> ExplicitOutcome {
    let has_queue_bound = config.max_queue_size.is_some();
    let enable_dpor =
        config.enable_dpor && dpor_obstacle(&code, plan_idx, config.default_buffer).is_none();
    match (enable_dpor, config.enable_symmetry) {
        (true, true) => {
            let mut red = crate::explicit::symmetry::CompositeReduction::new(
                crate::explicit::dpor::ActorDporReduction::for_plan(Arc::clone(&code), plan_idx)
                    .with_queue_bound(has_queue_bound),
                crate::explicit::symmetry::ChooseSymmetryReduction::for_plan(
                    Arc::clone(&code),
                    plan_idx,
                ),
            );
            let mut out = run_auto_with_reduction_and_context(
                core, code, plan_idx, registry, sm, config, &mut red,
            );
            out.stats.dpor_pruned_actions = red.first.pruned_count();
            out.stats.symmetry_pruned_actions = red.second.pruned_count();
            out.stats.choices_skipped = red.second.pruned_count();
            out
        }
        (true, false) => {
            let mut red =
                crate::explicit::dpor::ActorDporReduction::for_plan(Arc::clone(&code), plan_idx)
                    .with_queue_bound(has_queue_bound);
            run_auto_with_reduction_and_context(
                core, code, plan_idx, registry, sm, config, &mut red,
            )
        }
        (false, true) => {
            let mut red = crate::explicit::symmetry::ChooseSymmetryReduction::for_plan(
                Arc::clone(&code),
                plan_idx,
            );
            run_auto_with_reduction_and_context(
                core, code, plan_idx, registry, sm, config, &mut red,
            )
        }
        (false, false) => {
            let mut no_red = NoReduction;
            run_auto_with_reduction_and_context(
                core,
                code,
                plan_idx,
                registry,
                sm,
                config,
                &mut no_red,
            )
        }
    }
}

/// Runs hybrid `Auto` mode with a caller-supplied [`Reduction`]:
/// 1. Executes bounded explicit DFS (`ExplicitEngine::run_with_reduction`) using `config`'s
///    `max_states`, `max_depth`, `max_memory_bytes`, and `timeout_ms`.
/// 2. Returns immediately if exhaustive verification finishes (`exhaustive_completed == true`)
///    or discovers a real bug (`bugs_found > 0`), with `handed_off_to_bugfinding = false`.
/// 3. Otherwise hands off remaining budget to an adaptive multi-arm [`BugFindingEngine`]
///    portfolio cycling `Pct(3)`, `Pos`, and `Random`, marking
///    `stats.handed_off_to_bugfinding = true` and merging exploration counts.
pub fn run_auto_with_reduction<R: Reduction>(
    core: &CoreProgram,
    code: Arc<Code>,
    plan_idx: usize,
    registry: Arc<ForeignRegistry>,
    config: &ExplicitConfig,
    reduction: &mut R,
) -> ExplicitOutcome {
    run_auto_with_reduction_and_context(core, code, plan_idx, registry, None, config, reduction)
}

/// Runs hybrid `Auto` mode with a caller-supplied [`Reduction`] and optional [`SourceMap`].
pub fn run_auto_with_reduction_and_context<R: Reduction>(
    core: &CoreProgram,
    code: Arc<Code>,
    plan_idx: usize,
    registry: Arc<ForeignRegistry>,
    sm: Option<&SourceMap>,
    config: &ExplicitConfig,
    reduction: &mut R,
) -> ExplicitOutcome {
    let start_time = Instant::now();
    let mode_name = "auto";
    if let Some(early) =
        check_blocking_lints_early(core, &code, plan_idx, sm, config, mode_name, start_time)
    {
        return early;
    }
    let deadline = config
        .timeout_ms
        .map(|ms| start_time + Duration::from_millis(ms));

    // Phase 1: Bounded exhaustive explicit DFS (apply `expect_bug` once at the very end).
    let mut explicit_cfg = config.clone();
    explicit_cfg.mode = ExplicitMode::Dfs;
    explicit_cfg.expect_bug = false;
    explicit_cfg.fail_on_blocking_lints = false;

    let mut explicit_out = ExplicitEngine::run_with_reduction_and_context(
        core,
        Arc::clone(&code),
        plan_idx,
        Arc::clone(&registry),
        sm,
        &explicit_cfg,
        reduction,
    );

    if explicit_out.stats.exhaustive_completed || explicit_out.check.report.bugs_found > 0 {
        explicit_out.stats.handed_off_to_bugfinding = false;
        explicit_out.check.report.mode = mode_name.to_string();
        explicit_out.check.strategy_name = "auto".to_string();
        explicit_out.check.elapsed_ms = start_time.elapsed().as_millis() as u64;
        explicit_out
            .check
            .report
            .apply_expect_bug(config.expect_bug);
        return explicit_out;
    }

    // Phase 2: Exhaustive hit its state/depth/memory/time bound without finding a bug.
    // Seamlessly hand off to BugFindingEngine with an adaptive multi-arm portfolio.
    let portfolio = [
        Strategy::Pct {
            max_priority_switch_points: 3,
        },
        Strategy::Pos,
        Strategy::Random,
    ];

    let mut stats = explicit_out.stats;
    stats.handed_off_to_bugfinding = true;
    stats.exhaustive_completed = false;

    let mut total_schedules = explicit_out.check.report.schedules_explored;
    let mut total_pruned = explicit_out.check.pruned_schedules;
    let mut cov_agg = CoverageAggregator::new();
    cov_agg.merge_snapshot(&explicit_out.check.coverage_snapshot);

    let mut specs_without_events = explicit_out.check.report.specs_without_events.clone();
    let mut properties = explicit_out.check.report.properties.clone();
    let mut expected_violation = explicit_out.check.report.expected_violation.take();
    let mut liveness = explicit_out.check.report.liveness.take();
    let mut cut_at_step_bound = 0usize;
    let mut winning_arm: Option<CheckOutcome> = None;
    let mut timed_out = explicit_out.check.timed_out;

    let max_steps = config
        .auto_handoff_max_steps
        .unwrap_or_else(|| config.max_depth.clamp(200, 10_000));
    // Without `--max-steps`, keep the usual bound of fair schedules: deriving it from the search
    // depth would lower the liveness threshold and report specs that are merely hot for long.
    let max_fair_steps = config.auto_handoff_max_fair_steps.or_else(|| {
        config
            .auto_handoff_max_steps
            .is_none()
            .then(|| CheckConfig::default().step_bound())
    });
    let total_handoff_budget = config
        .auto_handoff_schedules
        .unwrap_or(AUTO_HANDOFF_ARM_SCHEDULES * portfolio.len());

    for (arm_idx, strategy) in portfolio.iter().enumerate() {
        let arm_schedules = {
            let base = total_handoff_budget / portfolio.len();
            let rem = total_handoff_budget % portfolio.len();
            base + usize::from(arm_idx < rem)
        };
        if arm_schedules == 0 {
            continue;
        }
        let remaining_ms = match deadline {
            Some(dl) => {
                let now = Instant::now();
                if now >= dl {
                    timed_out = true;
                    stats.limits.hit(LimitKind::Time);
                    break;
                }
                Some((dl - now).as_millis().max(1) as u64)
            }
            None => None,
        };

        let arm_seed = mix64(config.auto_handoff_seed, arm_idx as u64);

        let bf_cfg = CheckConfig {
            schedules: arm_schedules,
            max_steps,
            max_fair_steps,
            seed: arm_seed,
            strategy: strategy.clone(),
            workers: config.workers.max(1),
            timeout_ms: remaining_ms,
            max_queue_size: config.max_queue_size,
            default_buffer: config.default_buffer,
            liveness_temperature_threshold: None,
            run_lints: false,
            fail_on_blocking_lints: false,
            shrink_bug_trace: config.shrink_bug_trace,
            collect_coverage: true,
            stop_on_first_bug: true,
            invariants: config.invariants,
        };

        let arm_out = BugFindingEngine::check_with_context(
            Arc::clone(&code),
            plan_idx,
            Arc::clone(&registry),
            Some(core),
            sm,
            &bf_cfg,
            None,
        );

        total_schedules += arm_out.report.schedules_explored;
        total_pruned += arm_out.pruned_schedules;
        add_reports(&mut properties, &arm_out.report.properties);
        if let (Some(all), Some(arm)) =
            (&mut expected_violation, &arm_out.report.expected_violation)
        {
            all.add(&arm.other_bugs);
        }
        if let (Some(all), Some(arm)) = (&mut liveness, &arm_out.report.liveness) {
            for (spec, more) in all.specs.iter_mut().zip(&arm.specs) {
                spec.became_hot += more.became_hot;
            }
        }
        specs_without_events.retain(|s| arm_out.report.specs_without_events.contains(s));
        cut_at_step_bound += arm_out.report.exploration.schedules_cut_at_step_bound;
        cov_agg.merge_snapshot(&arm_out.coverage_snapshot);
        if arm_out.timed_out {
            timed_out = true;
            stats.limits.hit(LimitKind::Time);
        }

        if arm_out.report.bugs_found > 0 {
            winning_arm = Some(arm_out);
            break;
        }
        if timed_out {
            break;
        }
    }

    let coverage_summary = cov_agg.to_summary(&code);
    let elapsed_ms = start_time.elapsed().as_millis() as u64;

    let phase1 = explicit_out.check.report;
    let test_case = phase1.test_case;
    let lints = phase1.lints;
    let (bug, replay, bugs_found, trace, winning_seed, strategy_name) = match winning_arm {
        Some(win) => (
            win.report.bug,
            win.report.replay,
            win.report.bugs_found,
            win.trace,
            win.winning_seed,
            format!("auto({})", win.strategy_name),
        ),
        None => (None, None, 0, None, None, "auto(portfolio)".to_string()),
    };
    // The schedules only sample what the search left open, so its limits still decide the result.
    let mut report = CheckReport {
        schedules_explored: total_schedules,
        limits: stats
            .limits
            .to_hits(|kind| configured_bound(kind, &explicit_cfg)),
        exploration: Exploration {
            discarded_by_assume: total_pruned,
            schedules_cut_at_step_bound: cut_at_step_bound,
            ..phase1.exploration
        },
        liveness,
        expected_violation,
        specs_without_events,
        properties,
        bugs_found,
        lints,
        bug,
        replay,
        coverage: Some(coverage_summary),
        ..CheckReport::new(test_case, mode_name).with_default_buffer(config.default_buffer)
    }
    .settle(false);
    report.apply_expect_bug(config.expect_bug);

    ExplicitOutcome {
        check: CheckOutcome {
            report,
            trace,
            coverage_snapshot: cov_agg.into_snapshot(),
            strategy_name,
            seed: config.auto_handoff_seed,
            winning_seed,
            pruned_schedules: total_pruned,
            timed_out,
            elapsed_ms,
        },
        stats,
    }
}

/// Pure bytecode-level mutation operator applied to implementation machines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MutationOperator {
    /// Inverts conditional branch polarity (`JumpIfFalse <-> JumpIfTrue`).
    FlipBranch,
    /// Drops an asynchronous send (`Instr::Send` replaced with a no-op `Jump(pc + 1)`).
    DropSend,
    /// Inverts a relational/equality comparison (`Eq <-> Ne`, `Lt <-> Ge`, `Le <-> Gt`).
    InvertCompare,
}

/// Description of a bytecode mutant that was NOT caught by the protocol's specifications.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SurvivingMutant {
    pub mutant_id: usize,
    pub operator: MutationOperator,
    pub func_id: u32,
    pub func_name: String,
    pub owner_machine: Option<String>,
    pub pc: usize,
    pub description: String,
}

/// Aggregate mutation-testing report quantifying specification strength.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MutationReport {
    pub total_mutants: usize,
    pub killed: usize,
    pub survived: usize,
    pub mutation_score_pct: f64,
    pub surviving_mutants: Vec<SurvivingMutant>,
}

struct CandidateMutant {
    operator: MutationOperator,
    func_idx: usize,
    pc: usize,
    mutated_instr: Instr,
    description: String,
}

/// Collects deterministic bytecode mutation sites across all non-monitor functions in `code`. The
/// files of `others` belong to other projects, which have their own tests.
fn collect_mutants(code: &Code, others: &[FileId]) -> Vec<CandidateMutant> {
    let mut out = Vec::new();
    for (func_idx, fun) in code.funs.iter().enumerate() {
        // What a test gives to the model is not the implementation either.
        if fun.role.is_test_code() || others.contains(&fun.span.file) {
            continue;
        }
        // Never mutate `spec` or `scenario` monitor code — only mutate implementation logic.
        if let Some(owner_mid) = fun.owner
            && let Some(mdef) = code.machines.get(owner_mid as usize)
            && mdef.is_monitor()
        {
            continue;
        }

        for (pc, instr) in fun.instructions.iter().enumerate() {
            match *instr {
                Instr::JumpIfFalse(cond, target) => {
                    out.push(CandidateMutant {
                        operator: MutationOperator::FlipBranch,
                        func_idx,
                        pc,
                        mutated_instr: Instr::JumpIfTrue(cond, target),
                        description: format!(
                            "FlipBranch at {}@{pc}: JumpIfFalse -> JumpIfTrue",
                            fun.name
                        ),
                    });
                }
                Instr::JumpIfTrue(cond, target)
                    if !is_assert_guard_jump(&fun.instructions, pc, cond, target) =>
                {
                    out.push(CandidateMutant {
                        operator: MutationOperator::FlipBranch,
                        func_idx,
                        pc,
                        mutated_instr: Instr::JumpIfFalse(cond, target),
                        description: format!(
                            "FlipBranch at {}@{pc}: JumpIfTrue -> JumpIfFalse",
                            fun.name
                        ),
                    });
                }
                Instr::Send(_, _, _) => {
                    out.push(CandidateMutant {
                        operator: MutationOperator::DropSend,
                        func_idx,
                        pc,
                        mutated_instr: Instr::Jump((pc + 1) as u32),
                        description: format!("DropSend at {}@{pc}: Send -> Nop", fun.name),
                    });
                }
                Instr::Eq(d, l, r) if !feeds_direct_assert(&fun.instructions, pc, d) => {
                    out.push(CandidateMutant {
                        operator: MutationOperator::InvertCompare,
                        func_idx,
                        pc,
                        mutated_instr: Instr::Ne(d, l, r),
                        description: format!("InvertCompare at {}@{pc}: Eq -> Ne", fun.name),
                    });
                }
                Instr::Ne(d, l, r) if !feeds_direct_assert(&fun.instructions, pc, d) => {
                    out.push(CandidateMutant {
                        operator: MutationOperator::InvertCompare,
                        func_idx,
                        pc,
                        mutated_instr: Instr::Eq(d, l, r),
                        description: format!("InvertCompare at {}@{pc}: Ne -> Eq", fun.name),
                    });
                }
                Instr::Lt(d, l, r) if !feeds_direct_assert(&fun.instructions, pc, d) => {
                    out.push(CandidateMutant {
                        operator: MutationOperator::InvertCompare,
                        func_idx,
                        pc,
                        mutated_instr: Instr::Ge(d, l, r),
                        description: format!("InvertCompare at {}@{pc}: Lt -> Ge", fun.name),
                    });
                }
                Instr::Ge(d, l, r) if !feeds_direct_assert(&fun.instructions, pc, d) => {
                    out.push(CandidateMutant {
                        operator: MutationOperator::InvertCompare,
                        func_idx,
                        pc,
                        mutated_instr: Instr::Lt(d, l, r),
                        description: format!("InvertCompare at {}@{pc}: Ge -> Lt", fun.name),
                    });
                }
                Instr::Le(d, l, r) if !feeds_direct_assert(&fun.instructions, pc, d) => {
                    out.push(CandidateMutant {
                        operator: MutationOperator::InvertCompare,
                        func_idx,
                        pc,
                        mutated_instr: Instr::Gt(d, l, r),
                        description: format!("InvertCompare at {}@{pc}: Le -> Gt", fun.name),
                    });
                }
                Instr::Gt(d, l, r) if !feeds_direct_assert(&fun.instructions, pc, d) => {
                    out.push(CandidateMutant {
                        operator: MutationOperator::InvertCompare,
                        func_idx,
                        pc,
                        mutated_instr: Instr::Le(d, l, r),
                        description: format!("InvertCompare at {}@{pc}: Gt -> Le", fun.name),
                    });
                }
                _ => {}
            }
        }
    }
    out
}

/// Returns `true` if `Instr::JumpIfTrue(cond, target)` at `pc` is `p-vm`'s short-circuit guard
/// around an `assert cond, msg;` or `assume cond, msg;` block (whose final instruction at
/// `target - 1` is `Instr::Assert(cond, _)` or `Instr::Assume(cond, _)`).
fn is_assert_guard_jump(instructions: &[Instr], pc: usize, cond: u16, target: u32) -> bool {
    let t = target as usize;
    t > pc + 1
        && t <= instructions.len()
        && matches!(
            instructions[t - 1],
            Instr::Assert(r, _) | Instr::Assume(r, _) if r == cond
        )
}

/// Returns `true` if `dst` written at `pc` flows straight into an `Instr::Assert(reg, _)` or
/// `Instr::Assume(reg, _)` — either directly (scanning past any intervening message-construction
/// instructions like `LoadConst`, `LoadField`, `Format`, `Move`, or string `Add`) OR via `p-vm`'s
/// short-circuit `JumpIfTrue(reg, after)` guard around `assert expr, msg;`.
fn feeds_direct_assert(instructions: &[Instr], pc: usize, dst: u16) -> bool {
    let mut cur_reg = dst;
    for (offset, instr) in instructions.iter().skip(pc + 1).enumerate() {
        let cur_pc = pc + 1 + offset;
        match *instr {
            Instr::Assert(r, _) | Instr::Assume(r, _) if r == cur_reg => return true,
            Instr::JumpIfTrue(r, target)
                if r == cur_reg && is_assert_guard_jump(instructions, cur_pc, r, target) =>
            {
                return true;
            }
            Instr::Move(d, s) if s == cur_reg => {
                cur_reg = d;
            }
            Instr::LoadConst(d, _)
            | Instr::LoadDefault(d, _)
            | Instr::LoadField(d, _)
            | Instr::LoadThis(d)
            | Instr::LoadParam(d, _)
            | Instr::Format(d, _, _, _)
            | Instr::Move(d, _)
            | Instr::Add(d, _, _)
                if d != cur_reg => {}
            _ => return false,
        }
    }
    false
}

/// Applies clean bytecode mutations one at a time to `code`, runs the checker (`ExplicitEngine`
/// including `Auto` handoff when `config.mode == ExplicitMode::Auto`), and returns a
/// [`MutationReport`] quantifying how many mutants were killed by the protocol's specs.
pub fn run_mutation_check(
    core: &CoreProgram,
    code: Arc<Code>,
    plan_idx: usize,
    registry: Arc<ForeignRegistry>,
    config: &ExplicitConfig,
    max_mutants: Option<usize>,
) -> MutationReport {
    let mut candidates = collect_mutants(&code, &core.files_of_others);
    if let Some(limit) = max_mutants {
        candidates.truncate(limit);
    }

    let total_mutants = candidates.len();
    if total_mutants == 0 {
        return MutationReport {
            total_mutants: 0,
            killed: 0,
            survived: 0,
            mutation_score_pct: 100.0,
            surviving_mutants: Vec::new(),
        };
    }

    let mut mutant_cfg = config.clone();
    mutant_cfg.expect_bug = false;
    mutant_cfg.shrink_bug_trace = false;

    // What this test reaches without a mutation. Another test may have to reach the rest.
    let reached = if (config.invariants && !core.verif.reachables.is_empty())
        || !core.plans[plan_idx].reachables.is_empty()
        || plan_has_hot_spec(&code, plan_idx)
    {
        let registry = Arc::clone(&registry);
        ExplicitEngine::run(core, Arc::clone(&code), plan_idx, registry, &mutant_cfg)
            .check
            .report
            .goals(true)
    } else {
        Vec::new()
    };

    let mut killed = 0usize;
    let mut surviving_mutants = Vec::new();

    for (mutant_id, cand) in candidates.into_iter().enumerate() {
        let mut mutated = (*code).clone();
        mutated.funs[cand.func_idx].instructions[cand.pc] = cand.mutated_instr;
        let mutated_arc = Arc::new(mutated);

        let outcome = ExplicitEngine::run(
            core,
            mutated_arc,
            plan_idx,
            Arc::clone(&registry),
            &mutant_cfg,
        );

        // A mutant that only makes the search stop at a limit was not caught by a spec.
        let report = &outcome.check.report;
        let caught = match report.verdict {
            Verdict::Bug => true,
            Verdict::NotReached => report.goals(false).iter().any(|it| reached.contains(it)),
            _ => false,
        };
        if caught {
            killed += 1;
        } else {
            let fun = &code.funs[cand.func_idx];
            let owner_machine = fun
                .owner
                .and_then(|mid| code.machines.get(mid as usize))
                .map(|m| m.name.to_string());
            surviving_mutants.push(SurvivingMutant {
                mutant_id,
                operator: cand.operator,
                func_id: fun.id,
                func_name: fun.name.to_string(),
                owner_machine,
                pc: cand.pc,
                description: cand.description,
            });
        }
    }

    let survived = total_mutants - killed;
    let mutation_score_pct = ((killed as f64 / total_mutants as f64) * 10_000.0).round() / 100.0;

    MutationReport {
        total_mutants,
        killed,
        survived,
        mutation_score_pct,
        surviving_mutants,
    }
}
