//! Randomized BugFinding scheduling strategies (`Random`, `PCT`, `FairPCT`, `POS`,
//! `Probabilistic`, and `Replay`).

use p_vm::{ActionKind, MachineInstanceId, StepAction, TransitionMeta};
use rustc_hash::FxHashMap;

use crate::bugfinding::prng::Xoshiro256StarStar;

/// BugFinding exploration strategy.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Strategy {
    /// Uniform random selection over enabled actors (and uniform choice among `choose` values).
    ///
    /// Half of the schedules mostly let a machine finish its handler, see [`FINISH_HANDLER`].
    #[default]
    Random,
    /// Priority-Based Scheduling (PCT) with `max_priority_switch_points` priority drops.
    Pct { max_priority_switch_points: usize },
    /// PCT with weak-fairness starvation avoidance for liveness checking.
    FairPct { max_priority_switch_points: usize },
    /// Partial Order Sampling (POS): random actor priorities, re-rolling only executed and
    /// conflicting enabled actors after each step.
    Pos,
    /// Probabilistic delay-bounded scheduling: keeps running the preferred actor with probability
    /// `1 - delay_prob`, and switches randomly with probability `delay_prob`.
    Probabilistic { delay_prob: f64 },
    /// Replays a single deterministic strategy run using an explicit seed.
    ///
    /// `depth` is the run length that PCT had estimated for that schedule. It grows while a check
    /// runs, so it cannot be recomputed from the seed.
    Replay {
        seed: u64,
        depth: Option<usize>,
        strategy: Box<Strategy>,
    },
}

impl Strategy {
    /// Canonical lowercase strategy name used in reports and legacy logs.
    pub fn name(&self) -> &'static str {
        match self {
            Strategy::Random => "random",
            Strategy::Pct { .. } => "pct",
            Strategy::FairPct { .. } => "fairpct",
            Strategy::Pos => "pos",
            Strategy::Probabilistic { .. } => "probabilistic",
            Strategy::Replay { .. } => "replay",
        }
    }

    /// The strategy that picks the actions: the inner one for a replay, otherwise `self`.
    pub fn effective(&self) -> &Self {
        match self {
            Strategy::Replay { strategy, .. } => strategy.effective(),
            other => other,
        }
    }

    /// Whether no enabled machine is passed over forever. Only then does a spec that stays hot
    /// show a liveness bug (SEMANTICS 8.5). As in P 3, `pct` and `pos` do not promise this.
    pub fn is_fair(&self) -> bool {
        match self.effective() {
            Strategy::Random | Strategy::FairPct { .. } => true,
            Strategy::Probabilistic { delay_prob } => *delay_prob > 0.0,
            Strategy::Pct { .. } | Strategy::Pos | Strategy::Replay { .. } => false,
        }
    }

    /// The `--strategy` value that selects this strategy.
    pub fn spec(&self) -> String {
        match self {
            Strategy::Random | Strategy::Pos => self.name().to_string(),
            Strategy::Pct {
                max_priority_switch_points: d,
            }
            | Strategy::FairPct {
                max_priority_switch_points: d,
            } => format!("{}:{d}", self.name()),
            Strategy::Probabilistic { delay_prob } => format!("{}:{delay_prob}", self.name()),
            Strategy::Replay {
                seed,
                depth,
                strategy,
            } => match depth {
                Some(d) => format!("replay:{seed}@{d}:{}", strategy.spec()),
                None => format!("replay:{seed}:{}", strategy.spec()),
            },
        }
    }

    /// The `--strategy` value that repeats the schedule this strategy ran with `seed`.
    pub fn replay_spec(&self, seed: u64, depth: usize) -> String {
        let inner = self.effective();
        let needs_depth = matches!(inner, Strategy::Pct { .. } | Strategy::FairPct { .. });
        Strategy::Replay {
            seed,
            depth: needs_depth.then_some(depth),
            strategy: Box::new(inner.clone()),
        }
        .spec()
    }

    /// Parses a CLI `--strategy` specification (`random`, `pct`, `pct:3`, `fairpct`, `fairpct:5`,
    /// `pos`, `probabilistic`, `probabilistic:0.3`).
    pub fn parse(spec: &str) -> Result<Self, String> {
        let lower = spec.trim().to_ascii_lowercase();
        let (kind, param) = match lower.split_once(':') {
            Some((k, p)) => (k, Some(p)),
            None => (lower.as_str(), None),
        };
        match kind {
            "random" => Ok(Strategy::Random),
            "pct" => {
                let d = match param {
                    Some(p) => p
                        .parse::<usize>()
                        .map_err(|_| format!("invalid PCT switch count '{p}'"))?,
                    None => 3,
                };
                Ok(Strategy::Pct {
                    max_priority_switch_points: d,
                })
            }
            "fairpct" | "fair-pct" | "fair_pct" => {
                let d = match param {
                    Some(p) => p
                        .parse::<usize>()
                        .map_err(|_| format!("invalid FairPCT switch count '{p}'"))?,
                    None => 3,
                };
                Ok(Strategy::FairPct {
                    max_priority_switch_points: d,
                })
            }
            "pos" => Ok(Strategy::Pos),
            "probabilistic" | "prob" => {
                let p = match param {
                    Some(v) => v
                        .parse::<f64>()
                        .map_err(|_| format!("invalid probabilistic delay '{v}'"))?,
                    None => 0.3,
                };
                if !(0.0..=1.0).contains(&p) || p.is_nan() {
                    return Err(format!(
                        "probabilistic delay_prob must be in [0.0, 1.0], got {p}"
                    ));
                }
                Ok(Strategy::Probabilistic { delay_prob: p })
            }
            "replay" => {
                // `replay[:<seed>[@<depth>][:<inner strategy>]]`
                match param {
                    None => Ok(Strategy::Replay {
                        seed: 0,
                        depth: None,
                        strategy: Box::new(Strategy::Random),
                    }),
                    Some(rest) => {
                        let (seed_str, inner_opt) = match rest.split_once(':') {
                            Some((s, inner)) => (s, Some(inner)),
                            None => (rest, None),
                        };
                        let (seed_str, depth) = match seed_str.split_once('@') {
                            Some((s, d)) => {
                                let d = d
                                    .parse::<usize>()
                                    .map_err(|_| format!("invalid replay depth '{d}'"))?;
                                (s, Some(d))
                            }
                            None => (seed_str, None),
                        };
                        let seed = seed_str
                            .parse::<u64>()
                            .map_err(|_| format!("invalid replay seed '{seed_str}'"))?;
                        let inner = match inner_opt {
                            Some(s) => Strategy::parse(s)?,
                            None => Strategy::Random,
                        };
                        Ok(Strategy::Replay {
                            seed,
                            depth,
                            strategy: Box::new(inner),
                        })
                    }
                }
            }
            other => Err(format!(
                "unknown strategy '{other}' (expected one of: random, pct, fairpct, pos, probabilistic, replay)"
            )),
        }
    }
}

/// Extracts the owning actor `MachineInstanceId` of a [`StepAction`].
#[inline]
pub fn action_actor(action: StepAction) -> MachineInstanceId {
    match action {
        StepAction::RunActor(id) => id,
        StepAction::Choose { actor, .. } => actor,
    }
}

/// Groups enabled actions by distinct enabled actor while preserving deterministic order.
fn distinct_actors(enabled: &[StepAction], out: &mut Vec<MachineInstanceId>) {
    out.clear();
    for &act in enabled {
        let actor = action_actor(act);
        if out.last().copied() != Some(actor) && !out.contains(&actor) {
            out.push(actor);
        }
    }
}

/// Picks an action belonging to `actor` from `enabled`, choosing uniformly at random if `actor`
/// is at a `Choose` point with multiple choices.
fn pick_action_for_actor(
    enabled: &[StepAction],
    actor: MachineInstanceId,
    rng: &mut Xoshiro256StarStar,
) -> StepAction {
    let mut count = 0usize;
    let mut first = None;
    for &act in enabled {
        if action_actor(act) == actor {
            if first.is_none() {
                first = Some(act);
            }
            count += 1;
        }
    }
    if count <= 1 {
        return first.unwrap_or(enabled[0]);
    }
    let mut target = rng.gen_range(count);
    for &act in enabled {
        if action_actor(act) == actor {
            if target == 0 {
                return act;
            }
            target -= 1;
        }
    }
    first.unwrap_or(enabled[0])
}

/// How often a machine that paused in the middle of a handler simply goes on, in the half of the
/// `random` schedules that favour this.
///
/// Every pause is a chance to run other machines, and some bugs need that. Most do not: they need
/// whole handlers in the right order, which becomes unlikely if every pause switches at random.
/// One rule for all schedules is bad for one of the two kinds, so the schedules are split. On 27
/// bugs in this repository that takes 0.82 times the schedules of always switching at random, and
/// at worst 2.8 times; using 0.9 in every schedule is up to 43 times worse. It stays below 1, so
/// that every schedule is still fair and can still reach every order.
const FINISH_HANDLER: f64 = 0.9;

/// Per-schedule mutable scheduler state.
pub struct Scheduler {
    rng: Xoshiro256StarStar,
    kind: SchedulerKind,
    actor_scratch: Vec<MachineInstanceId>,
}

enum SchedulerKind {
    Random {
        /// Chance that a machine in the middle of a handler goes on.
        finish_handler: f64,
        /// The machine that ran last, if it is in the middle of a handler.
        paused: Option<MachineInstanceId>,
    },
    Pct {
        priorities: FxHashMap<MachineInstanceId, i64>,
        switch_points: Vec<usize>,
        next_low_priority: i64,
        fair: bool,
        wait_steps: FxHashMap<MachineInstanceId, usize>,
        fairness_window: usize,
        next_high_priority: i64,
    },
    Pos {
        priorities: FxHashMap<MachineInstanceId, u64>,
    },
    Probabilistic {
        delay_prob: f64,
        current_actor: Option<MachineInstanceId>,
    },
}

impl Scheduler {
    /// Creates a new per-schedule [`Scheduler`] seeded with `seed`.
    pub fn new(strategy: &Strategy, seed: u64, estimated_depth: usize) -> Self {
        let mut rng = Xoshiro256StarStar::from_seed(seed);
        let effective = match strategy {
            Strategy::Replay {
                strategy: inner, ..
            } => inner.as_ref(),
            other => other,
        };

        let kind = match effective {
            // Taken from the seed, so that a replay makes the same choice.
            Strategy::Random | Strategy::Replay { .. } => SchedulerKind::Random {
                finish_handler: if seed & 4 == 0 { 0.0 } else { FINISH_HANDLER },
                paused: None,
            },
            Strategy::Pct {
                max_priority_switch_points,
            } => {
                let switch_points =
                    sample_switch_points(&mut rng, *max_priority_switch_points, estimated_depth);
                SchedulerKind::Pct {
                    priorities: FxHashMap::default(),
                    switch_points,
                    next_low_priority: -1,
                    fair: false,
                    wait_steps: FxHashMap::default(),
                    fairness_window: usize::MAX,
                    next_high_priority: 1_000_000_000,
                }
            }
            Strategy::FairPct {
                max_priority_switch_points,
            } => {
                let switch_points =
                    sample_switch_points(&mut rng, *max_priority_switch_points, estimated_depth);
                SchedulerKind::Pct {
                    priorities: FxHashMap::default(),
                    switch_points,
                    next_low_priority: -1,
                    fair: true,
                    wait_steps: FxHashMap::default(),
                    fairness_window: 16,
                    next_high_priority: 1_000_000_000,
                }
            }
            Strategy::Pos => SchedulerKind::Pos {
                priorities: FxHashMap::default(),
            },
            Strategy::Probabilistic { delay_prob } => SchedulerKind::Probabilistic {
                delay_prob: delay_prob.clamp(0.0, 1.0),
                current_actor: None,
            },
        };

        Self {
            rng,
            kind,
            actor_scratch: Vec::with_capacity(16),
        }
    }

    /// Selects the next [`StepAction`] from a non-empty `enabled` slice.
    pub fn pick_action(&mut self, step: usize, enabled: &[StepAction]) -> StepAction {
        debug_assert!(!enabled.is_empty());

        distinct_actors(enabled, &mut self.actor_scratch);

        let chosen_actor = match &mut self.kind {
            SchedulerKind::Random {
                finish_handler,
                paused,
            } => match *paused {
                Some(a)
                    if *finish_handler > 0.0
                        && self.actor_scratch.contains(&a)
                        && self.rng.next_f64() < *finish_handler =>
                {
                    a
                }
                _ => {
                    let idx = self.rng.gen_range(self.actor_scratch.len());
                    self.actor_scratch[idx]
                }
            },
            SchedulerKind::Pct {
                priorities,
                switch_points,
                next_low_priority,
                fair,
                wait_steps,
                fairness_window,
                next_high_priority,
            } => {
                // Ensure every enabled actor has an initial random priority in [0, 1_000_000).
                for &actor in &self.actor_scratch {
                    priorities
                        .entry(actor)
                        .or_insert_with(|| (self.rng.next_u64() % 1_000_000) as i64);
                }

                // Weak fairness for FairPCT: boost any enabled actor waiting >= fairness_window.
                if *fair {
                    for &actor in &self.actor_scratch {
                        let w = wait_steps.entry(actor).or_insert(0);
                        if *w >= *fairness_window {
                            *next_high_priority += 1;
                            priorities.insert(actor, *next_high_priority);
                            *w = 0;
                        }
                    }
                }

                // Find highest-priority enabled actor.
                let mut best_actor = self.actor_scratch[0];
                let mut best_prio = priorities[&best_actor];
                for &actor in &self.actor_scratch[1..] {
                    let p = priorities[&actor];
                    if p > best_prio {
                        best_prio = p;
                        best_actor = actor;
                    }
                }

                // If this step is a scheduled PCT switch point and there are multiple enabled
                // actors, drop the highest-priority actor below all others and re-pick.
                if self.actor_scratch.len() > 1 && switch_points.binary_search(&step).is_ok() {
                    let drop_prio = *next_low_priority;
                    *next_low_priority -= 1;
                    priorities.insert(best_actor, drop_prio);

                    best_actor = self.actor_scratch[0];
                    best_prio = priorities[&best_actor];
                    for &actor in &self.actor_scratch[1..] {
                        let p = priorities[&actor];
                        if p > best_prio {
                            best_prio = p;
                            best_actor = actor;
                        }
                    }
                }

                if *fair {
                    for &actor in &self.actor_scratch {
                        if actor == best_actor {
                            wait_steps.insert(actor, 0);
                        } else {
                            *wait_steps.entry(actor).or_insert(0) += 1;
                        }
                    }
                }

                best_actor
            }
            SchedulerKind::Pos { priorities } => {
                for &actor in &self.actor_scratch {
                    priorities
                        .entry(actor)
                        .or_insert_with(|| self.rng.next_u64());
                }
                let mut best_actor = self.actor_scratch[0];
                let mut best_prio = priorities[&best_actor];
                for &actor in &self.actor_scratch[1..] {
                    let p = priorities[&actor];
                    if p > best_prio {
                        best_prio = p;
                        best_actor = actor;
                    }
                }
                best_actor
            }
            SchedulerKind::Probabilistic {
                delay_prob,
                current_actor,
            } => {
                let keep_current = current_actor.is_some_and(|a| self.actor_scratch.contains(&a));
                let chosen = if self.actor_scratch.len() == 1 {
                    self.actor_scratch[0]
                } else if keep_current && self.rng.next_f64() >= *delay_prob {
                    current_actor.unwrap()
                } else if keep_current {
                    let prev = current_actor.unwrap();
                    let mut pick_idx = self.rng.gen_range(self.actor_scratch.len() - 1);
                    let mut chosen = self.actor_scratch[0];
                    for &a in &self.actor_scratch {
                        if a == prev {
                            continue;
                        }
                        if pick_idx == 0 {
                            chosen = a;
                            break;
                        }
                        pick_idx -= 1;
                    }
                    chosen
                } else {
                    let idx = self.rng.gen_range(self.actor_scratch.len());
                    self.actor_scratch[idx]
                };
                *current_actor = Some(chosen);
                chosen
            }
        };

        pick_action_for_actor(enabled, chosen_actor, &mut self.rng)
    }

    /// Updates strategy state after `step` executed with `meta` (used by POS to re-roll only
    /// the executed actor and conflicting enabled actors).
    ///
    /// `mid_handler` says whether the executed actor paused in the middle of a handler.
    pub fn on_step(
        &mut self,
        enabled_before: &[StepAction],
        meta: &TransitionMeta,
        mid_handler: bool,
    ) {
        if let SchedulerKind::Random { paused, .. } = &mut self.kind {
            *paused = mid_handler.then_some(meta.actor);
        }
        if let SchedulerKind::Pos { priorities } = &mut self.kind {
            // Always re-roll the executed actor's priority.
            priorities.insert(meta.actor, self.rng.next_u64());

            // Re-roll any actor that received a message in this step (receiver-FIFO conflict).
            for send in &meta.sends {
                if let std::collections::hash_map::Entry::Occupied(mut entry) =
                    priorities.entry(send.receiver)
                {
                    entry.insert(self.rng.next_u64());
                }
            }

            // If newly created actors were spawned, give each a fresh priority immediately.
            if let ActionKind::Create { child } = meta.kind {
                priorities.insert(child, self.rng.next_u64());
            }
            for &child in &meta.created {
                priorities.insert(child, self.rng.next_u64());
            }

            // If this step touched shared monitor state, re-roll other enabled actors that could
            // race on the shared spec monitor.
            if meta.reads_shared_spec {
                for &act in enabled_before {
                    let other = action_actor(act);
                    if other != meta.actor {
                        priorities.insert(other, self.rng.next_u64());
                    }
                }
            }
        }
    }
}

fn sample_switch_points(
    rng: &mut Xoshiro256StarStar,
    count: usize,
    estimated_depth: usize,
) -> Vec<usize> {
    if count == 0 || estimated_depth <= 1 {
        return Vec::new();
    }
    let bound = estimated_depth.max(2);
    let mut pts = Vec::with_capacity(count);
    for _ in 0..count {
        pts.push(1 + rng.gen_range(bound - 1));
    }
    pts.sort_unstable();
    pts.dedup();
    pts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_strategy_variants() {
        assert_eq!(Strategy::parse("random").unwrap(), Strategy::Random);
        assert_eq!(
            Strategy::parse("pct").unwrap(),
            Strategy::Pct {
                max_priority_switch_points: 3
            }
        );
        assert_eq!(
            Strategy::parse("pct:5").unwrap(),
            Strategy::Pct {
                max_priority_switch_points: 5
            }
        );
        assert_eq!(
            Strategy::parse("fairpct:4").unwrap(),
            Strategy::FairPct {
                max_priority_switch_points: 4
            }
        );
        assert_eq!(Strategy::parse("pos").unwrap(), Strategy::Pos);
        assert_eq!(
            Strategy::parse("probabilistic:0.25").unwrap(),
            Strategy::Probabilistic { delay_prob: 0.25 }
        );
        assert!(Strategy::parse("probabilistic:1.5").is_err());
        assert!(Strategy::parse("unknown").is_err());
    }

    #[test]
    fn half_of_the_random_schedules_mostly_finish_a_handler() {
        let (a, b) = (MachineInstanceId(1), MachineInstanceId(2));
        let enabled = [StepAction::RunActor(a), StepAction::RunActor(b)];
        let times_a_goes_on = |seed: u64| {
            let mut s = Scheduler::new(&Strategy::Random, seed, 100);
            (0..1000)
                .filter(|&step| {
                    if let SchedulerKind::Random { paused, .. } = &mut s.kind {
                        *paused = Some(a);
                    }
                    s.pick_action(step, &enabled) == StepAction::RunActor(a)
                })
                .count()
        };
        for seed in [0, 1, 2, 3, 8] {
            assert!((400..600).contains(&times_a_goes_on(seed)));
        }
        // Not 1000: another machine must still be able to run at every pause.
        for seed in [4, 5, 6, 7, 12] {
            assert!((900..990).contains(&times_a_goes_on(seed)));
        }
    }

    #[test]
    fn m3_bookkeeping_runs_when_single_action_enabled() {
        let a = MachineInstanceId(1);
        let b = MachineInstanceId(2);
        let act_a = StepAction::RunActor(a);
        let act_b = StepAction::RunActor(b);

        // 1. FairPct: `wait_steps` must reset for `a` when `a` executes as the sole enabled actor,
        //    and its priority must be initialized.
        let mut fair = Scheduler::new(
            &Strategy::FairPct {
                max_priority_switch_points: 2,
            },
            42,
            64,
        );
        if let SchedulerKind::Pct {
            ref mut wait_steps, ..
        } = fair.kind
        {
            wait_steps.insert(a, 15);
        }
        assert_eq!(fair.pick_action(0, &[act_a]), act_a);
        if let SchedulerKind::Pct {
            ref priorities,
            ref wait_steps,
            ..
        } = fair.kind
        {
            assert!(
                priorities.contains_key(&a),
                "FairPct must initialize priority even when enabled.len() == 1"
            );
            assert_eq!(
                wait_steps.get(&a).copied(),
                Some(0),
                "FairPct must reset wait_steps for actor executing as sole enabled action"
            );
        }

        // 2. Probabilistic: `current_actor` must update to `a` when `a` executes alone so a
        //    subsequent multi-actor step with `delay_prob == 0.0` sticks with `a`.
        let mut prob = Scheduler::new(&Strategy::Probabilistic { delay_prob: 0.0 }, 7, 64);
        assert_eq!(prob.pick_action(0, &[act_a]), act_a);
        if let SchedulerKind::Probabilistic { current_actor, .. } = prob.kind {
            assert_eq!(
                current_actor,
                Some(a),
                "Probabilistic must update current_actor even when enabled.len() == 1"
            );
        }
        assert_eq!(prob.pick_action(1, &[act_b, act_a]), act_a);

        // 3. POS: priority must be initialized even when enabled.len() == 1.
        let mut pos = Scheduler::new(&Strategy::Pos, 99, 64);
        assert_eq!(pos.pick_action(0, &[act_a]), act_a);
        if let SchedulerKind::Pos { ref priorities } = pos.kind {
            assert!(
                priorities.contains_key(&a),
                "POS must initialize priority even when enabled.len() == 1"
            );
        }
    }
}
