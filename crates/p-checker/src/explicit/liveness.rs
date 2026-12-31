//! Emerson-Lei SCC fair-cycle liveness checker (Specialist `W3-A1`).
//!
//! Verifies P's temperature-based liveness properties (`hot` / `warm` / `cold` states on
//! `MachineKind::Spec` monitors; `MachineKind::Scenario` coverage monitors are always exempt)
//! over an explicit [`StateGraph`] built during DFS exploration.
//!
//! Fairness model (matching P / Zing / PChecker semantics):
//! - **Weak scheduling fairness**: every actor that is continuously enabled across all states
//!   of an accepting SCC must execute at least one transition inside the SCC. Machines that wait
//!   for the setup to end count as enabled, so a setup that never ends is not a fair cycle.
//!   A plain `action` is never due, so an actor with nothing else to do does not count as enabled.
//! - **Strong fairness per message**: a message that can be taken again and again is taken
//!   (SEMANTICS 8.3). With a `queue` and no actions this follows from the rule above, because a
//!   machine that runs must take its oldest message. Otherwise it may keep doing something else, so
//!   an SCC that never takes some message loses the states in which that message could be taken.
//! - **Weak fairness per `fair action` and `on null`** ([`FairStep`]): one that is possible every
//!   time the machine is ready is taken. An SCC that never takes it, and in which it is possible
//!   whenever its machine is ready, loses the states in which the machine is ready.
//! - **Strong fair-choice fairness (`$$`)**: every state inside an accepting SCC that is
//!   suspended on a fair nondeterministic choice (`$$`) must have **all** of its choice
//!   branches remain inside the SCC; otherwise that state cannot participate in any fair
//!   cycle and is iteratively pruned via Emerson-Lei SCC re-decomposition.
//! - **Unfair nondeterminism (`$`)**: imposes no choice-fairness constraint, so staying on
//!   one branch of `$` forever yields a valid liveness counterexample lasso.

use std::collections::VecDeque;

use p_ir::Expected;
use p_ir::p_sema::Temperature;
use p_vm::runtime::{MachineStage, Runtime};
use p_vm::{FairStep, MachineInstanceId, StepAction};
use rustc_hash::{FxHashMap, FxHashSet};

/// A single node in the explicit reachable [`StateGraph`].
#[derive(Debug, Clone)]
pub struct StateNode {
    pub state_id: usize,
    pub hash: u128,
    /// Current temperature of each `MachineKind::Spec` monitor (aligned with
    /// [`StateGraph::spec_monitors`]). `Scenario` monitors are excluded.
    pub spec_monitor_temps: Vec<Temperature>,
    /// Deduplicated actors with at least one enabled action in this state that is not a plain
    /// `action` of the model, and those that only wait for the setup to end.
    pub enabled_actors: Vec<MachineInstanceId>,
    /// Actors suspended on a fair `$$` choice in this state, with their choice domain size
    /// (typically `2` for boolean `$$`).
    pub fair_choose_actors: Vec<(MachineInstanceId, usize)>,
    /// The possible steps that must be taken if they are possible again and again: the messages.
    pub strong_steps: Vec<StepId>,
    /// The possible steps that must be taken if they are possible whenever their machine is ready.
    pub weak_steps: Vec<(MachineInstanceId, StepId)>,
    /// The machines with actions that are ready, or waiting in `receive`.
    pub ready_actors: Vec<MachineInstanceId>,
    /// `true` once all enabled outgoing transitions from this state have been explored.
    /// Restricting liveness checks to fully expanded nodes guarantees zero false positives
    /// even when exploration stops early on a state/depth/time bound.
    pub fully_expanded: bool,
}

/// A [`FairStep`] of one machine in a [`StateGraph`]. Equal steps share an id, because it makes no
/// difference which of them is taken.
pub type StepId = u32;

/// A directed transition edge in [`StateGraph`].
#[derive(Debug, Clone)]
pub struct GraphEdge {
    pub to: usize,
    pub action: StepAction,
    pub actor: MachineInstanceId,
    pub is_fair_choose: bool,
    pub chosen_branch: Option<usize>,
    /// Spec monitors that entered a `Temperature::Cold` state at any point during this transition
    /// (including transient mid-step `Hot -> Cold -> Hot` visits).
    pub visited_cold_monitors: Vec<MachineInstanceId>,
    /// The step of [`StateNode::strong_steps`] or [`StateNode::weak_steps`] that this is.
    pub fair_step: Option<StepId>,
}

/// Directed state graph recorded during explicit DFS for Emerson-Lei liveness checking.
#[derive(Debug, Clone, Default)]
pub struct StateGraph {
    /// `(monitor_instance_id, monitor_name)` for each `MachineKind::Spec` monitor.
    pub spec_monitors: Vec<(MachineInstanceId, String)>,
    pub nodes: Vec<StateNode>,
    pub edges: Vec<Vec<GraphEdge>>,
    step_ids: FxHashMap<(MachineInstanceId, FairStep), StepId>,
}

impl StateGraph {
    /// Creates an empty [`StateGraph`] initialized with the plan's `spec` monitors.
    pub fn new(spec_monitors: Vec<(MachineInstanceId, String)>) -> Self {
        Self {
            spec_monitors,
            nodes: Vec::new(),
            edges: Vec::new(),
            step_ids: FxHashMap::default(),
        }
    }

    /// The step that `action` is in `rt`, if fairness counts it on its own.
    pub fn step_of(&mut self, rt: &Runtime, action: StepAction) -> Option<StepId> {
        Some(self.id_of(action.actor(), rt.fair_step(action)?))
    }

    fn id_of(&mut self, actor: MachineInstanceId, step: FairStep) -> StepId {
        let next = self.step_ids.len() as StepId;
        *self.step_ids.entry((actor, step)).or_insert(next)
    }

    /// Creates an empty [`StateGraph`] inspecting `rt` for all `MachineKind::Spec` monitors.
    pub fn from_runtime(rt: &Runtime) -> Self {
        let spec_monitors = rt
            .spec_monitor_temperatures()
            .into_iter()
            .map(|(id, _)| {
                let name = rt
                    .machine_name(id)
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("Monitor({})", id.0));
                (id, name)
            })
            .collect();
        Self::new(spec_monitors)
    }

    /// Returns `true` if the plan has at least one `spec` monitor subject to liveness checks.
    #[inline]
    pub fn has_spec_monitors(&self) -> bool {
        !self.spec_monitors.is_empty()
    }

    /// Number of recorded states in the graph.
    #[inline]
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Total number of recorded directed edges in the graph.
    pub fn edge_count(&self) -> usize {
        self.edges.iter().map(Vec::len).sum()
    }

    /// Adds a pre-constructed [`StateNode`] to the graph, returning its assigned `state_id`.
    pub fn add_node(&mut self, mut node: StateNode) -> usize {
        let id = self.nodes.len();
        node.state_id = id;
        self.nodes.push(node);
        self.edges.push(Vec::new());
        id
    }

    /// Snapshots a [`StateNode`] directly from `rt` and `enabled` actions at `state_id`.
    pub fn add_node_from_runtime(
        &mut self,
        state_id: usize,
        hash: u128,
        rt: &Runtime,
        enabled: &[StepAction],
    ) {
        let spec_monitor_temps = rt
            .spec_monitor_temperatures()
            .into_iter()
            .map(|(_, t)| t)
            .collect();

        let mut enabled_actors = Vec::new();
        let (mut strong_steps, mut weak_steps) = (Vec::new(), Vec::new());
        for &act in enabled {
            let actor = action_actor(act);
            if !enabled_actors.contains(&actor) && !rt.is_optional(act) {
                enabled_actors.push(actor);
            }
            if let Some(step) = rt.fair_step(act) {
                let strong = step.is_strong();
                let id = self.id_of(actor, step);
                if strong {
                    strong_steps.push(id);
                } else {
                    weak_steps.push((actor, id));
                }
            }
        }
        enabled_actors.extend(rt.held_back_by_setup());

        let mut fair_choose_actors = Vec::new();
        let mut ready_actors = Vec::new();
        for m in rt.machines().iter().filter(|m| !m.halted) {
            match &m.stage {
                MachineStage::WaitingChoose {
                    fair: true,
                    choices,
                    ..
                } => fair_choose_actors.push((m.id, choices.len())),
                MachineStage::Idle | MachineStage::WaitingReceive { .. }
                    if rt.code().machines[m.machine_id as usize].has_actions() =>
                {
                    ready_actors.push(m.id);
                }
                _ => {}
            }
        }
        let node = StateNode {
            state_id,
            hash,
            spec_monitor_temps,
            enabled_actors,
            fair_choose_actors,
            strong_steps,
            weak_steps,
            ready_actors,
            fully_expanded: false,
        };
        if state_id == self.nodes.len() {
            self.nodes.push(node);
            self.edges.push(Vec::new());
        } else if state_id < self.nodes.len() {
            self.nodes[state_id] = node;
        }
    }

    /// Appends a directed transition edge from `from` to `edge.to`.
    #[inline]
    pub fn add_edge(&mut self, from: usize, edge: GraphEdge) {
        if let Some(adj) = self.edges.get_mut(from) {
            adj.push(edge);
        }
    }

    /// Marks `state_id` as having had all of its enabled outgoing transitions explored.
    #[inline]
    pub fn mark_fully_expanded(&mut self, state_id: usize) {
        if let Some(node) = self.nodes.get_mut(state_id) {
            node.fully_expanded = true;
        }
    }

    /// Estimates heap memory currently consumed by the graph (for `max_memory_bytes` capping).
    pub fn estimated_memory_bytes(&self) -> usize {
        let node_bytes = self.nodes.len() * (std::mem::size_of::<StateNode>() + 64);
        let edge_count: usize = self.edges.iter().map(Vec::len).sum();
        let edge_bytes = edge_count * std::mem::size_of::<GraphEdge>()
            + self.edges.len() * std::mem::size_of::<Vec<GraphEdge>>();
        let steps: usize = (self.nodes.iter())
            .map(|n| n.strong_steps.len() + 2 * n.weak_steps.len() + n.ready_actors.len())
            .sum();
        let kinds: usize = (self.step_ids.keys())
            .map(|(_, step)| match step {
                FairStep::Message(bytes) => bytes.len() + 48,
                FairStep::Action { .. } | FairStep::Null { .. } => 48,
            })
            .sum();
        node_bytes + edge_bytes + steps * std::mem::size_of::<StepId>() + kinds
    }
}

/// Concrete lasso counterexample proving a P liveness violation for a `spec` monitor.
#[derive(Debug, Clone)]
pub struct LivenessCounterexample {
    pub monitor_index: usize,
    pub monitor_id: MachineInstanceId,
    pub monitor_name: String,
    pub hot_state_id: usize,
    pub prefix_actions: Vec<StepAction>,
    pub cycle_actions: Vec<StepAction>,
    pub scc_size: usize,
}

impl LivenessCounterexample {
    /// Returns the combined lasso action sequence (`prefix` followed by one full `cycle`).
    pub fn combined_actions(&self) -> Vec<StepAction> {
        let mut out = Vec::with_capacity(self.prefix_actions.len() + self.cycle_actions.len());
        out.extend_from_slice(&self.prefix_actions);
        out.extend_from_slice(&self.cycle_actions);
        out
    }
}

/// Outcome of Emerson-Lei SCC liveness verification across all `spec` monitors.
#[derive(Debug, Clone, Default)]
pub struct LivenessCheckResult {
    pub sccs_checked: usize,
    pub counterexample: Option<LivenessCounterexample>,
    /// A cycle for a spec that the test does not expect to be violated.
    pub others: Vec<LivenessCounterexample>,
}

/// Extracts the executing actor from a [`StepAction`].
#[inline]
pub fn action_actor(action: StepAction) -> MachineInstanceId {
    action.actor()
}

/// Runs iterative Tarjan's Strongly Connected Components algorithm on the subgraph induced
/// by `allowed`, returning all **non-trivial** SCCs (`len > 1` or self-loop).
///
/// Uses an explicit heap stack so arbitrarily deep state graphs never overflow the call stack.
pub fn tarjan_nontrivial_sccs(graph: &StateGraph, allowed: &[bool]) -> Vec<Vec<usize>> {
    tarjan_nontrivial_sccs_masked(graph, allowed, None)
}

/// Runs iterative Tarjan's SCC algorithm restricted to `node_allowed` and an optional per-edge
/// mask `edge_allowed`, returning all **non-trivial** SCCs (`len > 1` or an allowed self-loop).
fn tarjan_nontrivial_sccs_masked(
    graph: &StateGraph,
    node_allowed: &[bool],
    edge_allowed: Option<&[Vec<bool>]>,
) -> Vec<Vec<usize>> {
    let n = graph.nodes.len();
    debug_assert_eq!(node_allowed.len(), n);

    let mut index = vec![u32::MAX; n];
    let mut lowlink = vec![0u32; n];
    let mut on_stack = vec![false; n];
    let mut tarjan_stack: Vec<usize> = Vec::new();
    let mut call_stack: Vec<(usize, usize)> = Vec::new();
    let mut next_index: u32 = 0;
    let mut sccs: Vec<Vec<usize>> = Vec::new();

    for start in 0..n {
        if !node_allowed[start] || index[start] != u32::MAX {
            continue;
        }

        index[start] = next_index;
        lowlink[start] = next_index;
        next_index += 1;
        tarjan_stack.push(start);
        on_stack[start] = true;
        call_stack.push((start, 0));

        while let Some((u, edge_idx)) = call_stack.last_mut() {
            let u = *u;
            let adj = &graph.edges[u];
            if *edge_idx < adj.len() {
                let ei = *edge_idx;
                let v = adj[ei].to;
                *edge_idx += 1;
                if !node_allowed[v] || edge_allowed.is_some_and(|mask| !mask[u][ei]) {
                    continue;
                }
                if index[v] == u32::MAX {
                    index[v] = next_index;
                    lowlink[v] = next_index;
                    next_index += 1;
                    tarjan_stack.push(v);
                    on_stack[v] = true;
                    call_stack.push((v, 0));
                } else if on_stack[v] {
                    lowlink[u] = lowlink[u].min(index[v]);
                }
            } else {
                call_stack.pop();
                if lowlink[u] == index[u] {
                    let mut scc = Vec::new();
                    while let Some(w) = tarjan_stack.pop() {
                        on_stack[w] = false;
                        scc.push(w);
                        if w == u {
                            break;
                        }
                    }
                    let is_nontrivial = scc.len() > 1
                        || graph.edges[u].iter().enumerate().any(|(ei, e)| {
                            e.to == u
                                && node_allowed[e.to]
                                && edge_allowed.is_none_or(|mask| mask[u][ei])
                        });
                    if is_nontrivial {
                        sccs.push(scc);
                    }
                }
                if let Some(&(parent, _)) = call_stack.last() {
                    lowlink[parent] = lowlink[parent].min(lowlink[u]);
                }
            }
        }
    }

    sccs
}

/// Runs exact Emerson-Lei fair-cycle liveness verification across every `MachineKind::Spec`
/// monitor recorded in `graph`.
///
/// If the test expects a violation, only its spec gives a counterexample. What the other specs show
/// is in [`LivenessCheckResult::others`].
pub fn check_liveness(graph: &StateGraph, expected: Option<&Expected>) -> LivenessCheckResult {
    let Some(expected) = expected else {
        return check_specs(graph, |_| true);
    };
    let is_expected = |name: &str| matches!(expected, Expected::Spec(_, spec) if spec == name);
    let mut result = check_specs(graph, is_expected);
    let others = check_specs(graph, |name| !is_expected(name));
    result.sccs_checked += others.sccs_checked;
    result.others = others.counterexample.into_iter().collect();
    result
}

fn check_specs(graph: &StateGraph, look_at: impl Fn(&str) -> bool) -> LivenessCheckResult {
    let n = graph.nodes.len();
    if n == 0 || graph.spec_monitors.is_empty() {
        return LivenessCheckResult::default();
    }

    let mut total_sccs_checked = 0usize;

    for (mon_idx, (mon_id, mon_name)) in graph.spec_monitors.iter().enumerate() {
        if !look_at(mon_name) {
            continue;
        }
        // Restrict to fully expanded states where monitor `mon_idx` is NOT `Cold`
        // (i.e. `Hot` or `Warm`), and exclude any transition edge where `mon_id` visited a
        // `Cold` state transiently mid-step (`Hot -> Cold -> Hot`).
        let mut allowed = vec![false; n];
        let mut any_hot = false;
        for (u, node) in graph.nodes.iter().enumerate() {
            if !node.fully_expanded {
                continue;
            }
            let temp = node
                .spec_monitor_temps
                .get(mon_idx)
                .copied()
                .unwrap_or(Temperature::Cold);
            if temp != Temperature::Cold {
                allowed[u] = true;
                if temp == Temperature::Hot {
                    any_hot = true;
                }
            }
        }

        if !any_hot {
            continue;
        }

        let mut edge_allowed: Vec<Vec<bool>> = graph
            .edges
            .iter()
            .enumerate()
            .map(|(u, adj)| {
                if !allowed[u] {
                    vec![false; adj.len()]
                } else {
                    adj.iter()
                        .map(|e| allowed[e.to] && !e.visited_cold_monitors.contains(mon_id))
                        .collect()
                }
            })
            .collect();

        let mut worklist: Vec<Vec<usize>> =
            tarjan_nontrivial_sccs_masked(graph, &allowed, Some(&edge_allowed));
        let mut in_scc = vec![false; n];

        while let Some(scc) = worklist.pop() {
            total_sccs_checked += 1;

            // 1. Must contain at least one `Hot` state for monitor `mon_idx`.
            let has_hot = scc.iter().any(|&u| {
                graph.nodes[u].spec_monitor_temps.get(mon_idx).copied() == Some(Temperature::Hot)
            });
            if !has_hot {
                continue;
            }

            for &u in &scc {
                in_scc[u] = true;
            }

            // 2. Strong choice fairness (`$$`) via edge-masked pruning:
            //    If `(u, actor)` has an allowed `$$` edge staying in `scc` but some branch
            //    `0..domain_size` leaves `scc` (or was excluded for visiting `Cold`), prune ONLY
            //    `actor`'s `$$` edges out of `u` — never deleting node `u` itself, so other
            //    actors' transitions from `u` remain available — then re-decompose via
            //    edge-masked Tarjan.
            let mut pruned_any_edge = false;
            for &u in &scc {
                let node = &graph.nodes[u];
                if node.fair_choose_actors.is_empty() {
                    continue;
                }
                for &(actor, domain_size) in &node.fair_choose_actors {
                    let has_in_scc_fair_edge = graph.edges[u].iter().enumerate().any(|(ei, e)| {
                        edge_allowed[u][ei] && in_scc[e.to] && e.is_fair_choose && e.actor == actor
                    });
                    if !has_in_scc_fair_edge {
                        continue;
                    }
                    let all_branches_stay = (0..domain_size).all(|branch| {
                        graph.edges[u].iter().enumerate().any(|(ei, e)| {
                            edge_allowed[u][ei]
                                && in_scc[e.to]
                                && e.is_fair_choose
                                && e.actor == actor
                                && e.chosen_branch == Some(branch)
                        })
                    });
                    if !all_branches_stay {
                        for (ei, e) in graph.edges[u].iter().enumerate() {
                            if edge_allowed[u][ei] && e.is_fair_choose && e.actor == actor {
                                edge_allowed[u][ei] = false;
                                pruned_any_edge = true;
                            }
                        }
                    }
                }
            }

            if pruned_any_edge {
                let sub_sccs = tarjan_nontrivial_sccs_masked(graph, &in_scc, Some(&edge_allowed));
                for &u in &scc {
                    in_scc[u] = false;
                }
                worklist.extend(sub_sccs);
                continue;
            }

            // 3. Weak scheduling fairness:
            //    Compute the set of actors continuously enabled in ALL states of `scc`.
            //    Every such actor must execute at least one allowed edge inside `scc`.
            let always_enabled = compute_always_enabled(graph, &scc);
            let mut executed_actors: FxHashSet<MachineInstanceId> = FxHashSet::default();
            for &u in &scc {
                for (ei, e) in graph.edges[u].iter().enumerate() {
                    if edge_allowed[u][ei] && in_scc[e.to] {
                        executed_actors.insert(e.actor);
                    }
                }
            }

            let starved_actor = always_enabled
                .iter()
                .find(|a| !executed_actors.contains(a))
                .copied();

            if starved_actor.is_some() {
                // No cycle inside `scc` can satisfy weak fairness for the starved actor.
                for &u in &scc {
                    in_scc[u] = false;
                }
                continue;
            }

            // 4. Steps that fairness counts on their own. A cycle that never takes some message must
            //    avoid every state in which it could be taken. A cycle that never takes some other
            //    step must avoid every state in which the machine is ready, unless it is ready
            //    somewhere without being able to take the step.
            let taken: FxHashSet<StepId> = scc
                .iter()
                .flat_map(|&u| graph.edges[u].iter().zip(&edge_allowed[u]))
                .filter(|(e, allowed)| **allowed && in_scc[e.to])
                .filter_map(|(e, _)| e.fair_step)
                .collect();
            let due: FxHashSet<MachineInstanceId> = scc
                .iter()
                .flat_map(|&u| &graph.nodes[u].weak_steps)
                .filter(|(_, step)| !taken.contains(step))
                .filter(|&&step| find_ready_without(graph, &scc, step).is_none())
                .map(|(actor, _)| *actor)
                .collect();
            let ignored: Vec<usize> = scc
                .iter()
                .copied()
                .filter(|&u| {
                    let node = &graph.nodes[u];
                    node.strong_steps.iter().any(|step| !taken.contains(step))
                        || node.ready_actors.iter().any(|actor| due.contains(actor))
                })
                .collect();
            if !ignored.is_empty() {
                for &u in &ignored {
                    in_scc[u] = false;
                }
                let sub_sccs = tarjan_nontrivial_sccs_masked(graph, &in_scc, Some(&edge_allowed));
                for &u in &scc {
                    in_scc[u] = false;
                }
                worklist.extend(sub_sccs);
                continue;
            }

            // 5. Fair accepting SCC found! Reconstruct concrete fair lasso witness.
            let witness = reconstruct_lasso(
                graph,
                mon_idx,
                *mon_id,
                mon_name,
                &scc,
                &in_scc,
                &edge_allowed,
                &always_enabled,
            );
            for &u in &scc {
                in_scc[u] = false;
            }
            return LivenessCheckResult {
                sccs_checked: total_sccs_checked,
                counterexample: Some(witness),
                others: Vec::new(),
            };
        }
    }

    LivenessCheckResult {
        sccs_checked: total_sccs_checked,
        counterexample: None,
        others: Vec::new(),
    }
}

/// The first of `nodes` in which the machine of `step` is ready but cannot take the step.
fn find_ready_without(
    graph: &StateGraph,
    nodes: &[usize],
    step: (MachineInstanceId, StepId),
) -> Option<usize> {
    nodes.iter().copied().find(|&u| {
        let node = &graph.nodes[u];
        node.ready_actors.contains(&step.0) && !node.weak_steps.contains(&step)
    })
}

/// Computes the intersection of `enabled_actors` across all states in `scc`.
fn compute_always_enabled(graph: &StateGraph, scc: &[usize]) -> Vec<MachineInstanceId> {
    let Some(&first) = scc.first() else {
        return Vec::new();
    };
    let mut acc = graph.nodes[first].enabled_actors.clone();
    for &u in &scc[1..] {
        let enabled = &graph.nodes[u].enabled_actors;
        acc.retain(|a| enabled.contains(a));
        if acc.is_empty() {
            break;
        }
    }
    acc
}

/// Reconstructs a concrete fair lasso counterexample:
/// 1. Shortest BFS prefix from root `0` to the nearest `Hot` state `h` in `scc`.
/// 2. Closed cycle inside `(scc, edge_allowed)` starting and ending at `h` that:
///    - iteratively discharges weak scheduling fairness over the *actually visited cycle nodes*
///      (either executing every continuously enabled actor or visiting a state in `scc` where it
///      is disabled),
///    - takes every message that can be taken somewhere along the cycle, and every `fair action`
///      that is possible whenever its machine is ready along the cycle, and
///    - covers every allowed branch of every fair `$$` choice touched anywhere along the cycle,
///      including along the return path back to `h`.
#[allow(clippy::too_many_arguments)]
fn reconstruct_lasso(
    graph: &StateGraph,
    mon_idx: usize,
    mon_id: MachineInstanceId,
    mon_name: &str,
    scc: &[usize],
    in_scc: &[bool],
    edge_allowed: &[Vec<bool>],
    always_enabled: &[MachineInstanceId],
) -> LivenessCounterexample {
    let n = graph.nodes.len();
    let mut is_hot_target = vec![false; n];
    let mut fallback_hot = scc[0];
    for &u in scc {
        if graph.nodes[u].spec_monitor_temps.get(mon_idx).copied() == Some(Temperature::Hot) {
            is_hot_target[u] = true;
            fallback_hot = u;
        }
    }

    // 1. BFS from root `0` to the nearest `Hot` state in `scc`.
    let (hot_state_id, prefix_actions) =
        bfs_prefix_to_target(graph, &is_hot_target).unwrap_or((fallback_hot, Vec::new()));

    // 2. Seed required fairness edges inside `(scc, edge_allowed)`:
    //    - At least one allowed edge per SCC-wide `always_enabled` actor.
    let mut required_edges: VecDeque<(usize, usize)> = VecDeque::new();
    let mut required_nodes: VecDeque<usize> = VecDeque::new();
    for &actor in always_enabled {
        if let Some(edge_ref) =
            find_allowed_actor_edge_in_scc(graph, scc, in_scc, edge_allowed, actor)
        {
            required_edges.push_back(edge_ref);
        }
    }

    let mut cycle_actions: Vec<StepAction> = Vec::new();
    let mut visited_nodes_vec: Vec<usize> = vec![hot_state_id];
    let mut visited_nodes_set: FxHashSet<usize> = FxHashSet::default();
    visited_nodes_set.insert(hot_state_id);
    let mut visited_fair_pairs: FxHashSet<(usize, MachineInstanceId)> = FxHashSet::default();
    let mut executed_actors: FxHashSet<MachineInstanceId> = FxHashSet::default();
    // The steps counted on their own that the cycle takes, or that are already scheduled.
    let mut taken: FxHashSet<StepId> = FxHashSet::default();
    let mut cur = hot_state_id;

    // Seed fair-choose edges if the starting hot node has allowed fair `$$` edges in `scc`.
    enqueue_fair_choose_edges(
        graph,
        in_scc,
        edge_allowed,
        cur,
        &mut visited_fair_pairs,
        &mut required_edges,
    );

    loop {
        while let Some((src, edge_i)) = required_edges.pop_front() {
            if cur != src
                && let Some(path) = bfs_path_in_scc(graph, in_scc, edge_allowed, cur, src, false)
            {
                for (from_node, step_ei) in path {
                    let e = &graph.edges[from_node][step_ei];
                    cycle_actions.push(e.action);
                    executed_actors.insert(e.actor);
                    taken.extend(e.fair_step);
                    cur = e.to;
                    if visited_nodes_set.insert(cur) {
                        visited_nodes_vec.push(cur);
                    }
                    enqueue_fair_choose_edges(
                        graph,
                        in_scc,
                        edge_allowed,
                        cur,
                        &mut visited_fair_pairs,
                        &mut required_edges,
                    );
                }
            }

            let edge = &graph.edges[src][edge_i];
            cycle_actions.push(edge.action);
            executed_actors.insert(edge.actor);
            taken.extend(edge.fair_step);
            cur = edge.to;
            if visited_nodes_set.insert(cur) {
                visited_nodes_vec.push(cur);
            }
            enqueue_fair_choose_edges(
                graph,
                in_scc,
                edge_allowed,
                cur,
                &mut visited_fair_pairs,
                &mut required_edges,
            );
        }

        while let Some(target_node) = required_nodes.pop_front() {
            if visited_nodes_set.contains(&target_node) || cur == target_node {
                continue;
            }
            if let Some(path) =
                bfs_path_in_scc(graph, in_scc, edge_allowed, cur, target_node, false)
            {
                for (from_node, step_ei) in path {
                    let e = &graph.edges[from_node][step_ei];
                    cycle_actions.push(e.action);
                    executed_actors.insert(e.actor);
                    taken.extend(e.fair_step);
                    cur = e.to;
                    if visited_nodes_set.insert(cur) {
                        visited_nodes_vec.push(cur);
                    }
                    enqueue_fair_choose_edges(
                        graph,
                        in_scc,
                        edge_allowed,
                        cur,
                        &mut visited_fair_pairs,
                        &mut required_edges,
                    );
                }
            }
        }

        // Close the loop back to `hot_state_id` inside the coverage loop so any fair `$$` node
        // touched along the return path also has all of its allowed branches covered.
        let must_take_edge = cycle_actions.is_empty();
        if (must_take_edge || cur != hot_state_id)
            && let Some(back) = bfs_path_in_scc(
                graph,
                in_scc,
                edge_allowed,
                cur,
                hot_state_id,
                must_take_edge,
            )
        {
            for (from_node, step_ei) in back {
                let e = &graph.edges[from_node][step_ei];
                cycle_actions.push(e.action);
                executed_actors.insert(e.actor);
                taken.extend(e.fair_step);
                cur = e.to;
                if visited_nodes_set.insert(cur) {
                    visited_nodes_vec.push(cur);
                }
                enqueue_fair_choose_edges(
                    graph,
                    in_scc,
                    edge_allowed,
                    cur,
                    &mut visited_fair_pairs,
                    &mut required_edges,
                );
            }
        }

        if !required_edges.is_empty() {
            continue;
        }

        // Iteratively verify weak scheduling fairness over the *actually visited cycle nodes*:
        // every actor continuously enabled across `visited_nodes_vec` must either execute at
        // least once or visit a state in `scc` where it is disabled.
        let cycle_always_enabled = compute_always_enabled(graph, &visited_nodes_vec);
        let mut added_weak_fairness = false;
        for actor in cycle_always_enabled {
            if executed_actors.contains(&actor) {
                continue;
            }
            if let Some(edge_ref) =
                find_allowed_actor_edge_in_scc(graph, scc, in_scc, edge_allowed, actor)
            {
                required_edges.push_back(edge_ref);
                added_weak_fairness = true;
            } else if let Some(&disabling_node) = scc
                .iter()
                .find(|&&u| !graph.nodes[u].enabled_actors.contains(&actor))
            {
                required_nodes.push_back(disabling_node);
                added_weak_fairness = true;
            }
        }

        // The same for the steps counted on their own. A message that can be taken along the cycle
        // must be taken in it. Any other step must be taken too, or the cycle must pass a state in
        // which the machine is ready but cannot take it.
        let edge_with = |step: StepId| {
            scc.iter().find_map(|&u| {
                let ei = (0..graph.edges[u].len()).find(|&ei| {
                    let e = &graph.edges[u][ei];
                    edge_allowed[u][ei] && in_scc[e.to] && e.fair_step == Some(step)
                })?;
                Some((u, ei))
            })
        };
        let cycle_nodes: Vec<usize> = visited_nodes_vec.clone();
        for &u in &cycle_nodes {
            for &step in &graph.nodes[u].strong_steps {
                if taken.insert(step)
                    && let Some(edge) = edge_with(step)
                {
                    required_edges.push_back(edge);
                    added_weak_fairness = true;
                }
            }
            for &step in &graph.nodes[u].weak_steps {
                if taken.contains(&step.1)
                    || find_ready_without(graph, &cycle_nodes, step).is_some()
                {
                    continue;
                }
                taken.insert(step.1);
                if let Some(edge) = edge_with(step.1) {
                    required_edges.push_back(edge);
                    added_weak_fairness = true;
                } else if let Some(node) = find_ready_without(graph, scc, step) {
                    required_nodes.push_back(node);
                    added_weak_fairness = true;
                }
            }
        }

        if !added_weak_fairness {
            break;
        }
    }

    LivenessCounterexample {
        monitor_index: mon_idx,
        monitor_id: mon_id,
        monitor_name: mon_name.to_string(),
        hot_state_id,
        prefix_actions,
        cycle_actions,
        scc_size: scc.len(),
    }
}

fn find_allowed_actor_edge_in_scc(
    graph: &StateGraph,
    scc: &[usize],
    in_scc: &[bool],
    edge_allowed: &[Vec<bool>],
    actor: MachineInstanceId,
) -> Option<(usize, usize)> {
    for &u in scc {
        for (ei, e) in graph.edges[u].iter().enumerate() {
            if edge_allowed[u][ei] && in_scc[e.to] && e.actor == actor {
                return Some((u, ei));
            }
        }
    }
    None
}

fn enqueue_fair_choose_edges(
    graph: &StateGraph,
    in_scc: &[bool],
    edge_allowed: &[Vec<bool>],
    node_id: usize,
    visited_fair_pairs: &mut FxHashSet<(usize, MachineInstanceId)>,
    required_edges: &mut VecDeque<(usize, usize)>,
) {
    let node = &graph.nodes[node_id];
    if node.fair_choose_actors.is_empty() {
        return;
    }
    for &(actor, domain_size) in &node.fair_choose_actors {
        let has_allowed_in_scc = graph.edges[node_id].iter().enumerate().any(|(ei, e)| {
            edge_allowed[node_id][ei] && in_scc[e.to] && e.is_fair_choose && e.actor == actor
        });
        if !has_allowed_in_scc || !visited_fair_pairs.insert((node_id, actor)) {
            continue;
        }
        for branch in 0..domain_size {
            if let Some((ei, _)) = graph.edges[node_id].iter().enumerate().find(|(ei, e)| {
                edge_allowed[node_id][*ei]
                    && in_scc[e.to]
                    && e.is_fair_choose
                    && e.actor == actor
                    && e.chosen_branch == Some(branch)
            }) {
                required_edges.push_back((node_id, ei));
            }
        }
    }
}

/// Shortest BFS path from root `0` to any node `u` with `targets[u] == true`.
fn bfs_prefix_to_target(graph: &StateGraph, targets: &[bool]) -> Option<(usize, Vec<StepAction>)> {
    let n = graph.nodes.len();
    if n == 0 {
        return None;
    }
    if targets[0] {
        return Some((0, Vec::new()));
    }

    let mut visited = vec![false; n];
    let mut parent: Vec<Option<(usize, StepAction)>> = vec![None; n];
    let mut queue = VecDeque::new();
    visited[0] = true;
    queue.push_back(0usize);

    while let Some(u) = queue.pop_front() {
        for e in &graph.edges[u] {
            if visited[e.to] {
                continue;
            }
            visited[e.to] = true;
            parent[e.to] = Some((u, e.action));
            if targets[e.to] {
                let mut actions = Vec::new();
                let mut cur = e.to;
                while let Some((p, act)) = parent[cur] {
                    actions.push(act);
                    cur = p;
                }
                actions.reverse();
                return Some((e.to, actions));
            }
            queue.push_back(e.to);
        }
    }

    None
}

/// Shortest BFS path from `src` to `dst` staying strictly inside `(in_scc, edge_allowed)`.
/// Returns `(from_node, edge_index)` pairs along the path.
/// If `require_nonempty` is `true` and `src == dst`, finds the shortest non-empty cycle back to `src`.
fn bfs_path_in_scc(
    graph: &StateGraph,
    in_scc: &[bool],
    edge_allowed: &[Vec<bool>],
    src: usize,
    dst: usize,
    require_nonempty: bool,
) -> Option<Vec<(usize, usize)>> {
    if src == dst && !require_nonempty {
        return Some(Vec::new());
    }

    let n = graph.nodes.len();
    let mut visited = vec![false; n];
    let mut parent: Vec<Option<(usize, usize)>> = vec![None; n];
    let mut queue = VecDeque::new();

    if !require_nonempty {
        visited[src] = true;
    }
    for (ei, e) in graph.edges[src].iter().enumerate() {
        if !edge_allowed[src][ei] || !in_scc[e.to] {
            continue;
        }
        if e.to == dst {
            return Some(vec![(src, ei)]);
        }
        if !visited[e.to] {
            visited[e.to] = true;
            parent[e.to] = Some((src, ei));
            queue.push_back(e.to);
        }
    }

    while let Some(u) = queue.pop_front() {
        for (ei, e) in graph.edges[u].iter().enumerate() {
            if !edge_allowed[u][ei] || !in_scc[e.to] {
                continue;
            }
            if e.to == dst {
                let mut steps = vec![(u, ei)];
                let mut cur = u;
                while cur != src {
                    let (p, p_ei) = parent[cur]?;
                    steps.push((p, p_ei));
                    cur = p;
                }
                steps.reverse();
                return Some(steps);
            }
            if !visited[e.to] {
                visited[e.to] = true;
                parent[e.to] = Some((u, ei));
                queue.push_back(e.to);
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct TracedCycle {
        visited_nodes: Vec<usize>,
        executed_actors: FxHashSet<MachineInstanceId>,
        fair_branches: FxHashSet<(usize, MachineInstanceId, usize)>,
    }

    /// Helper to trace a reconstructed lasso cycle through `graph`.
    fn trace_cycle(graph: &StateGraph, cx: &LivenessCounterexample) -> TracedCycle {
        let mut cur = 0usize;
        for &act in &cx.prefix_actions {
            let e = graph.edges[cur]
                .iter()
                .find(|e| e.action == act)
                .expect("prefix action must match graph edge");
            cur = e.to;
        }
        assert_eq!(cur, cx.hot_state_id, "prefix must end at hot_state_id");

        let mut visited_nodes = vec![cur];
        let mut executed_actors = FxHashSet::default();
        let mut fair_branches = FxHashSet::default();

        for &act in &cx.cycle_actions {
            let e = graph.edges[cur]
                .iter()
                .find(|e| e.action == act)
                .expect("cycle action must match graph edge");
            executed_actors.insert(e.actor);
            if e.is_fair_choose
                && let Some(b) = e.chosen_branch
            {
                fair_branches.insert((cur, e.actor, b));
            }
            cur = e.to;
            if !visited_nodes.contains(&cur) {
                visited_nodes.push(cur);
            }
        }
        assert_eq!(
            cur, cx.hot_state_id,
            "cycle must close back to hot_state_id"
        );
        assert!(!cx.cycle_actions.is_empty(), "cycle must be non-empty");
        TracedCycle {
            visited_nodes,
            executed_actors,
            fair_branches,
        }
    }

    #[test]
    fn h1_reconstruct_lasso_enforces_weak_fairness_over_visited_cycle_nodes() {
        // SCC = {0, 1, 2}, all Hot for monitor M(0):
        // - Actors: A(1), B(2).
        // - At nodes 0 and 1: BOTH A and B are enabled, and A has a tight 0 <-> 1 loop.
        // - At node 2: ONLY A is enabled (B is disabled), so SCC-wide `always_enabled` is {A} only!
        //   (B is NOT SCC-wide always_enabled because B is disabled at node 2.)
        // - Edges:
        //   0 --A--> 1, 1 --A--> 0, 1 --A--> 2, 2 --A--> 0.
        // Without iterative per-cycle weak fairness, `reconstruct_lasso` would emit `0 -> 1 -> 0`
        // where B is continuously enabled across all visited cycle nodes {0, 1} yet NEVER runs!
        // With H-1 fixed, `reconstruct_lasso` MUST visit node 2 (disabling B) before closing.
        let mon = MachineInstanceId(0);
        let a = MachineInstanceId(1);
        let b = MachineInstanceId(2);

        let mut g = StateGraph::new(vec![(mon, "M".to_string())]);
        let n0 = g.add_node(StateNode {
            state_id: 0,
            hash: 10,
            spec_monitor_temps: vec![Temperature::Hot],
            enabled_actors: vec![a, b],
            fair_choose_actors: Vec::new(),
            strong_steps: Vec::new(),
            weak_steps: Vec::new(),
            ready_actors: Vec::new(),
            fully_expanded: true,
        });
        let n1 = g.add_node(StateNode {
            state_id: 1,
            hash: 11,
            spec_monitor_temps: vec![Temperature::Hot],
            enabled_actors: vec![a, b],
            fair_choose_actors: Vec::new(),
            strong_steps: Vec::new(),
            weak_steps: Vec::new(),
            ready_actors: Vec::new(),
            fully_expanded: true,
        });
        let n2 = g.add_node(StateNode {
            state_id: 2,
            hash: 12,
            spec_monitor_temps: vec![Temperature::Hot],
            enabled_actors: vec![a],
            fair_choose_actors: Vec::new(),
            strong_steps: Vec::new(),
            weak_steps: Vec::new(),
            ready_actors: Vec::new(),
            fully_expanded: true,
        });

        g.add_edge(
            n0,
            GraphEdge {
                to: n1,
                action: StepAction::RunActor(a),
                actor: a,
                is_fair_choose: false,
                chosen_branch: None,
                visited_cold_monitors: Vec::new(),
                fair_step: None,
            },
        );
        // Distinct actions on n1 so trace_cycle resolves unambiguously.
        g.add_edge(
            n1,
            GraphEdge {
                to: n0,
                action: StepAction::Choose {
                    actor: a,
                    choice: 0,
                },
                actor: a,
                is_fair_choose: false,
                chosen_branch: None,
                visited_cold_monitors: Vec::new(),
                fair_step: None,
            },
        );
        g.add_edge(
            n1,
            GraphEdge {
                to: n2,
                action: StepAction::Choose {
                    actor: a,
                    choice: 1,
                },
                actor: a,
                is_fair_choose: false,
                chosen_branch: None,
                visited_cold_monitors: Vec::new(),
                fair_step: None,
            },
        );
        g.add_edge(
            n2,
            GraphEdge {
                to: n0,
                action: StepAction::RunActor(a),
                actor: a,
                is_fair_choose: false,
                chosen_branch: None,
                visited_cold_monitors: Vec::new(),
                fair_step: None,
            },
        );

        let res = check_liveness(&g, None);
        let cx = res
            .counterexample
            .expect("SCC {0,1,2} has a valid weakly fair hot cycle");
        let traced = trace_cycle(&g, &cx);

        // Every actor continuously enabled across the ACTUALLY VISITED cycle nodes must execute.
        let cycle_always = compute_always_enabled(&g, &traced.visited_nodes);
        for actor in &cycle_always {
            assert!(
                traced.executed_actors.contains(actor),
                "H-1 violation: actor {actor:?} is continuously enabled across visited cycle nodes {:?} but never executed in {:?}",
                traced.visited_nodes,
                cx.cycle_actions
            );
        }
        assert!(
            traced.visited_nodes.contains(&n2),
            "cycle must visit disabling node n2 to satisfy weak fairness for actor B"
        );
    }

    #[test]
    fn h1_reconstruct_lasso_covers_fair_choose_on_return_path() {
        // SCC = {0, 1, 2}, all Hot:
        // - 0 --A--> 1
        // - 1 --B--> 2  (return path from 1 to 0 passes through node 2!)
        // - 2 has fair `$$` choice for actor P (domain 2):
        //     branch 0: 2 --P(0)--> 0
        //     branch 1: 2 --P(1)--> 1
        // Without wrapping the return path inside the fair-choose coverage loop, returning
        // `1 -> 2 -> 0` only takes branch 0 of `(2, P)` and omits branch 1!
        let mon = MachineInstanceId(0);
        let a = MachineInstanceId(1);
        let b = MachineInstanceId(2);
        let p = MachineInstanceId(3);

        let mut g = StateGraph::new(vec![(mon, "M".to_string())]);
        let n0 = g.add_node(StateNode {
            state_id: 0,
            hash: 20,
            spec_monitor_temps: vec![Temperature::Hot],
            enabled_actors: vec![a],
            fair_choose_actors: Vec::new(),
            strong_steps: Vec::new(),
            weak_steps: Vec::new(),
            ready_actors: Vec::new(),
            fully_expanded: true,
        });
        let n1 = g.add_node(StateNode {
            state_id: 1,
            hash: 21,
            spec_monitor_temps: vec![Temperature::Hot],
            enabled_actors: vec![b],
            fair_choose_actors: Vec::new(),
            strong_steps: Vec::new(),
            weak_steps: Vec::new(),
            ready_actors: Vec::new(),
            fully_expanded: true,
        });
        let n2 = g.add_node(StateNode {
            state_id: 2,
            hash: 22,
            spec_monitor_temps: vec![Temperature::Hot],
            enabled_actors: vec![p],
            fair_choose_actors: vec![(p, 2)],
            strong_steps: Vec::new(),
            weak_steps: Vec::new(),
            ready_actors: Vec::new(),
            fully_expanded: true,
        });

        g.add_edge(
            n0,
            GraphEdge {
                to: n1,
                action: StepAction::RunActor(a),
                actor: a,
                is_fair_choose: false,
                chosen_branch: None,
                visited_cold_monitors: Vec::new(),
                fair_step: None,
            },
        );
        g.add_edge(
            n1,
            GraphEdge {
                to: n2,
                action: StepAction::RunActor(b),
                actor: b,
                is_fair_choose: false,
                chosen_branch: None,
                visited_cold_monitors: Vec::new(),
                fair_step: None,
            },
        );
        g.add_edge(
            n2,
            GraphEdge {
                to: n0,
                action: StepAction::Choose {
                    actor: p,
                    choice: 0,
                },
                actor: p,
                is_fair_choose: true,
                chosen_branch: Some(0),
                visited_cold_monitors: Vec::new(),
                fair_step: None,
            },
        );
        g.add_edge(
            n2,
            GraphEdge {
                to: n1,
                action: StepAction::Choose {
                    actor: p,
                    choice: 1,
                },
                actor: p,
                is_fair_choose: true,
                chosen_branch: Some(1),
                visited_cold_monitors: Vec::new(),
                fair_step: None,
            },
        );

        let res = check_liveness(&g, None);
        let cx = res
            .counterexample
            .expect("SCC {0,1,2} has a valid fair hot cycle");
        let traced = trace_cycle(&g, &cx);
        assert!(traced.visited_nodes.contains(&n2));
        assert!(
            traced.fair_branches.contains(&(n2, p, 0))
                && traced.fair_branches.contains(&(n2, p, 1)),
            "H-1 violation: return-path fair `$$` node n2 must cover BOTH branches 0 and 1, got {:?}",
            traced.fair_branches
        );
    }

    /// A graph over one hot spec and the machine 1, which always runs. A node is the list of
    /// messages that can be taken in it; an edge is `(from, to, message taken)`.
    fn message_graph(nodes: &[&[StepId]], edges: &[(usize, usize, Option<StepId>)]) -> StateGraph {
        let actor = MachineInstanceId(1);
        let mut g = StateGraph::new(vec![(MachineInstanceId(0), "M".to_string())]);
        for (state_id, takeable) in nodes.iter().enumerate() {
            g.add_node(StateNode {
                state_id,
                hash: state_id as u128,
                spec_monitor_temps: vec![Temperature::Hot],
                enabled_actors: vec![actor],
                fair_choose_actors: Vec::new(),
                strong_steps: takeable.to_vec(),
                weak_steps: Vec::new(),
                ready_actors: Vec::new(),
                fully_expanded: true,
            });
        }
        for (i, &(from, to, delivered)) in edges.iter().enumerate() {
            g.add_edge(
                from,
                GraphEdge {
                    to,
                    // Different for each edge, so that `trace_cycle` can tell them apart.
                    action: StepAction::Choose { actor, choice: i },
                    actor,
                    is_fair_choose: false,
                    chosen_branch: None,
                    visited_cold_monitors: Vec::new(),
                    fair_step: delivered,
                },
            );
        }
        g
    }

    fn messages_taken(g: &StateGraph, cx: &LivenessCounterexample) -> Vec<StepId> {
        let mut taken: Vec<StepId> = cx
            .cycle_actions
            .iter()
            .filter_map(|a| match a {
                StepAction::Choose { choice, .. } => {
                    g.edges.iter().flatten().find_map(|e| match e.action {
                        StepAction::Choose { choice: c, .. } if c == *choice => Some(e.fair_step),
                        _ => None,
                    })?
                }
                _ => None,
            })
            .collect();
        taken.sort_unstable();
        taken.dedup();
        taken
    }

    #[test]
    fn a_cycle_that_starves_a_message_is_not_a_bug() {
        // Message 7 can be taken all the time, but the cycle only ever takes message 5.
        let g = message_graph(&[&[5, 7], &[7]], &[(0, 1, Some(5)), (1, 0, None)]);
        assert!(check_liveness(&g, None).counterexample.is_none());
        // Also if it can be taken only now and then.
        let g = message_graph(&[&[5, 7], &[]], &[(0, 1, Some(5)), (1, 0, None)]);
        assert!(check_liveness(&g, None).counterexample.is_none());
        // Without message 7 the same cycle is a bug.
        let g = message_graph(&[&[5], &[]], &[(0, 1, Some(5)), (1, 0, None)]);
        assert!(check_liveness(&g, None).counterexample.is_some());
    }

    #[test]
    fn a_message_taken_outside_the_cycle_does_not_count() {
        // Taking message 7 leads out of the cycle for good, to a node without a successor.
        let g = message_graph(
            &[&[5, 7], &[5, 7], &[]],
            &[(0, 1, Some(5)), (1, 0, Some(5)), (0, 2, Some(7))],
        );
        assert!(check_liveness(&g, None).counterexample.is_none());
    }

    #[test]
    fn a_smaller_cycle_that_avoids_the_starved_message_is_found() {
        // Nodes 0 and 1 form a fair cycle. Node 2, in the same component, offers message 7,
        // which nothing takes.
        let g = message_graph(
            &[&[], &[], &[7]],
            &[(0, 1, None), (1, 0, None), (1, 2, None), (2, 0, None)],
        );
        let cx = check_liveness(&g, None).counterexample.expect("fair cycle");
        let traced = trace_cycle(&g, &cx);
        assert!(!traced.visited_nodes.contains(&2), "{traced:?}");
    }

    #[test]
    fn the_reported_cycle_takes_every_message_it_could_take() {
        // The short cycle 0 -> 1 -> 0 starves message 7; the detour over node 2 takes it.
        let g = message_graph(
            &[&[5, 7], &[], &[5]],
            &[
                (0, 1, Some(5)),
                (1, 0, None),
                (0, 2, Some(7)),
                (2, 1, Some(5)),
            ],
        );
        let cx = check_liveness(&g, None).counterexample.expect("fair cycle");
        assert_eq!(messages_taken(&g, &cx), [5, 7]);
    }

    /// Whether the nodes `set` (a bit mask) can be the infinitely repeated part of a fair run,
    /// straight from the definition: hot all the time, strongly connected, and no machine or
    /// message left out. A fair choice that is made again and again takes every branch, so one
    /// with a branch that leaves `set` is not made at all.
    fn is_fair_set(g: &StateGraph, set: u32) -> bool {
        let inside = |n: usize| set & (1 << n) != 0;
        let nodes: Vec<usize> = (0..g.nodes.len()).filter(|&n| inside(n)).collect();
        let edges: Vec<(usize, &GraphEdge)> = nodes
            .iter()
            .flat_map(|&n| g.edges[n].iter().map(move |e| (n, e)))
            .filter(|(_, e)| inside(e.to) && e.visited_cold_monitors.is_empty())
            .collect();
        let edges: Vec<(usize, &GraphEdge)> = edges
            .iter()
            .copied()
            .filter(|(n, e)| {
                e.chosen_branch.is_none()
                    || (0..2).all(|branch| {
                        edges.iter().any(|(source, other)| {
                            source == n
                                && other.actor == e.actor
                                && other.chosen_branch == Some(branch)
                        })
                    })
            })
            .collect();
        let reach = |from: usize| {
            let mut seen = 0u32;
            let mut todo = vec![from];
            while let Some(n) = todo.pop() {
                for (_, e) in edges.iter().filter(|(source, _)| *source == n) {
                    if seen & (1 << e.to) == 0 {
                        seen |= 1 << e.to;
                        todo.push(e.to);
                    }
                }
            }
            seen
        };
        let actors: FxHashSet<MachineInstanceId> = nodes
            .iter()
            .flat_map(|&n| g.nodes[n].enabled_actors.iter().copied())
            .collect();
        !nodes.is_empty()
            && nodes
                .iter()
                .all(|&n| g.nodes[n].spec_monitor_temps[0] == Temperature::Hot)
            && nodes.iter().all(|&n| reach(n) == set)
            && actors.iter().all(|a| {
                edges.iter().any(|(_, e)| e.actor == *a)
                    || nodes
                        .iter()
                        .any(|&n| !g.nodes[n].enabled_actors.contains(a))
            })
            && nodes
                .iter()
                .flat_map(|&n| &g.nodes[n].strong_steps)
                .all(|step| edges.iter().any(|(_, e)| e.fair_step == Some(*step)))
            && nodes
                .iter()
                .flat_map(|&n| &g.nodes[n].weak_steps)
                .all(|step| {
                    let ready = |n: &&usize| g.nodes[**n].ready_actors.contains(&step.0);
                    edges.iter().any(|(_, e)| e.fair_step == Some(step.1))
                        || !(nodes.iter().filter(ready))
                            .all(|&n| g.nodes[n].weak_steps.contains(step))
                })
    }

    /// A small random graph with two machines, three messages, cold steps and fair choices.
    fn random_graph(seed: u64) -> StateGraph {
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut below = |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 32) as usize % n
        };
        let actors = [MachineInstanceId(1), MachineInstanceId(2)];
        let mut g = StateGraph::new(vec![(MachineInstanceId(0), "M".to_string())]);
        let size = 2 + below(5);
        // What can happen in a node, which decides its edges: whose step it is, the step that
        // fairness counts, the branch of a fair choice, and whether it is a plain action.
        type Step = (MachineInstanceId, Option<StepId>, Option<usize>, bool);
        let mut steps: Vec<Vec<Step>> = Vec::new();
        for state_id in 0..size {
            let mut here: Vec<Step> = Vec::new();
            let mut fair_choose_actors = Vec::new();
            let mut ready_actors = Vec::new();
            let mut weak_steps = Vec::new();
            for (i, &actor) in actors.iter().enumerate() {
                match below(5) {
                    0 => {}
                    1 => {
                        fair_choose_actors.push((actor, 2));
                        here.push((actor, None, Some(0), false));
                        here.push((actor, None, Some(1), false));
                    }
                    2 => here.push((actor, None, None, false)),
                    _ => {
                        // Steps belong to one machine. Messages come first.
                        let own = |k: usize| (4 * i + k) as StepId;
                        for k in 0..2 {
                            if below(5) < 2 {
                                here.push((actor, Some(own(k)), None, false));
                            }
                        }
                        // A machine without actions is not recorded as ready.
                        if below(4) != 0 {
                            ready_actors.push(actor);
                            for k in 2..4 {
                                if below(2) == 0 {
                                    here.push((actor, Some(own(k)), None, false));
                                    weak_steps.push((actor, own(k)));
                                }
                            }
                            if below(3) == 0 {
                                here.push((actor, None, None, true));
                            }
                        }
                    }
                }
            }
            let mut enabled_actors: Vec<_> = (here.iter())
                .filter(|step| !step.3)
                .map(|step| step.0)
                .collect();
            enabled_actors.dedup();
            let weak = |id: &StepId| weak_steps.iter().any(|(_, w)| w == id);
            g.add_node(StateNode {
                state_id,
                hash: state_id as u128,
                spec_monitor_temps: vec![if below(8) == 0 {
                    Temperature::Cold
                } else {
                    Temperature::Hot
                }],
                enabled_actors,
                fair_choose_actors,
                strong_steps: (here.iter().filter_map(|step| step.1))
                    .filter(|id| !weak(id))
                    .collect(),
                weak_steps,
                ready_actors,
                fully_expanded: true,
            });
            steps.push(here);
        }
        let mut count = 0;
        for (from, here) in steps.into_iter().enumerate() {
            for (actor, fair_step, chosen_branch, _) in here {
                let cold = below(12) == 0;
                g.add_edge(
                    from,
                    GraphEdge {
                        to: below(size),
                        action: StepAction::Choose {
                            actor,
                            choice: count,
                        },
                        actor,
                        is_fair_choose: chosen_branch.is_some(),
                        chosen_branch,
                        visited_cold_monitors: if cold {
                            vec![MachineInstanceId(0)]
                        } else {
                            Vec::new()
                        },
                        fair_step,
                    },
                );
                count += 1;
            }
        }
        g
    }

    #[test]
    fn random_graphs_give_the_verdict_of_the_definition() {
        let (mut bugs, mut starved, mut idle_actions) = (0, 0, 0);
        for seed in 0..40_000 {
            let g = random_graph(seed);
            let mut reachable = 1u32;
            for _ in 0..g.nodes.len() {
                for (n, edges) in g.edges.iter().enumerate() {
                    if reachable & (1 << n) != 0 {
                        reachable = edges.iter().fold(reachable, |r, e| r | 1 << e.to);
                    }
                }
            }
            if reachable.count_ones() as usize != g.nodes.len() {
                continue; // The checker records only states that it has reached.
            }
            let fair = |g: &StateGraph| (1..1u32 << g.nodes.len()).any(|set| is_fair_set(g, set));
            let expected = fair(&g);
            let found = check_liveness(&g, None).counterexample;
            assert_eq!(found.is_some(), expected, "seed {seed}: {g:#?}");
            if let Some(cx) = found {
                bugs += 1;
                let set = trace_cycle(&g, &cx).visited_nodes;
                let set = set.into_iter().fold(0, |set, n| set | 1 << n);
                // The cycle itself is fair, not only the component it is taken from.
                let mut only_cycle = g.clone();
                for edges in &mut only_cycle.edges {
                    edges.retain(|e| cx.cycle_actions.contains(&e.action));
                }
                assert!(is_fair_set(&only_cycle, set), "seed {seed}: {cx:?} {g:#?}");
            } else {
                // How often the rule for messages decides, and the one for the other steps.
                let mut without = g.clone();
                without
                    .nodes
                    .iter_mut()
                    .for_each(|n| n.strong_steps.clear());
                starved += usize::from(fair(&without));
                let mut without = g.clone();
                without.nodes.iter_mut().for_each(|n| n.weak_steps.clear());
                idle_actions += usize::from(fair(&without));
            }
        }
        let counts = [bugs, starved, idle_actions];
        assert!(counts.iter().all(|&n| n > 500), "{counts:?}");
    }
}
