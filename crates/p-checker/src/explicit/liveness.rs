//! Emerson-Lei SCC fair-cycle liveness checker (Specialist `W3-A1`).
//!
//! Verifies P's temperature-based liveness properties (`hot` / `warm` / `cold` states on
//! `MachineKind::Spec` monitors; `MachineKind::Scenario` coverage monitors are always exempt)
//! over an explicit [`StateGraph`] built during DFS exploration.
//!
//! Fairness model (matching P / Zing / PChecker semantics):
//! - **Weak scheduling fairness**: every actor that is continuously enabled across all states
//!   of an accepting SCC must execute at least one transition inside the SCC.
//! - **Strong fair-choice fairness (`$$`)**: every state inside an accepting SCC that is
//!   suspended on a fair nondeterministic choice (`$$`) must have **all** of its choice
//!   branches remain inside the SCC; otherwise that state cannot participate in any fair
//!   cycle and is iteratively pruned via Emerson-Lei SCC re-decomposition.
//! - **Unfair nondeterminism (`$`)**: imposes no choice-fairness constraint, so staying on
//!   one branch of `$` forever yields a valid liveness counterexample lasso.

use std::collections::VecDeque;

use p_ir::p_sema::Temperature;
use p_vm::runtime::{MachineStage, Runtime};
use p_vm::{MachineInstanceId, StepAction};
use rustc_hash::FxHashSet;

/// A single node in the explicit reachable [`StateGraph`].
#[derive(Debug, Clone)]
pub struct StateNode {
    pub state_id: usize,
    pub hash: u128,
    /// Current temperature of each `MachineKind::Spec` monitor (aligned with
    /// [`StateGraph::spec_monitors`]). `Scenario` monitors are excluded.
    pub spec_monitor_temps: Vec<Temperature>,
    /// Deduplicated actors that have at least one enabled action in this state.
    pub enabled_actors: Vec<MachineInstanceId>,
    /// Actors suspended on a fair `$$` choice in this state, with their choice domain size
    /// (typically `2` for boolean `$$`).
    pub fair_choose_actors: Vec<(MachineInstanceId, usize)>,
    /// `true` once all enabled outgoing transitions from this state have been explored.
    /// Restricting liveness checks to fully expanded nodes guarantees zero false positives
    /// even when exploration stops early on a state/depth/time bound.
    pub fully_expanded: bool,
}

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
}

/// Directed state graph recorded during explicit DFS for Emerson-Lei liveness checking.
#[derive(Debug, Clone, Default)]
pub struct StateGraph {
    /// `(monitor_instance_id, monitor_name)` for each `MachineKind::Spec` monitor.
    pub spec_monitors: Vec<(MachineInstanceId, String)>,
    pub nodes: Vec<StateNode>,
    pub edges: Vec<Vec<GraphEdge>>,
}

impl StateGraph {
    /// Creates an empty [`StateGraph`] initialized with the plan's `spec` monitors.
    pub fn new(spec_monitors: Vec<(MachineInstanceId, String)>) -> Self {
        Self {
            spec_monitors,
            nodes: Vec::new(),
            edges: Vec::new(),
        }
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
        for &act in enabled {
            let actor = action_actor(act);
            if !enabled_actors.contains(&actor) {
                enabled_actors.push(actor);
            }
        }

        let mut fair_choose_actors = Vec::new();
        for m in rt.machines() {
            if !m.halted
                && let MachineStage::WaitingChoose {
                    fair: true,
                    choices,
                    ..
                } = &m.stage
            {
                fair_choose_actors.push((m.id, choices.len()));
            }
        }

        if state_id == self.nodes.len() {
            self.nodes.push(StateNode {
                state_id,
                hash,
                spec_monitor_temps,
                enabled_actors,
                fair_choose_actors,
                fully_expanded: false,
            });
            self.edges.push(Vec::new());
        } else if state_id < self.nodes.len() {
            self.nodes[state_id] = StateNode {
                state_id,
                hash,
                spec_monitor_temps,
                enabled_actors,
                fair_choose_actors,
                fully_expanded: false,
            };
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
        node_bytes + edge_bytes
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
}

/// Extracts the executing actor from a [`StepAction`].
#[inline]
pub fn action_actor(action: StepAction) -> MachineInstanceId {
    match action {
        StepAction::RunActor(actor) | StepAction::Choose { actor, .. } => actor,
    }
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
pub fn check_liveness(graph: &StateGraph) -> LivenessCheckResult {
    let n = graph.nodes.len();
    if n == 0 || graph.spec_monitors.is_empty() {
        return LivenessCheckResult::default();
    }

    let mut total_sccs_checked = 0usize;

    for (mon_idx, (mon_id, mon_name)) in graph.spec_monitors.iter().enumerate() {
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

            // 4. Fair accepting SCC found! Reconstruct concrete fair lasso witness.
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
            };
        }
    }

    LivenessCheckResult {
        sccs_checked: total_sccs_checked,
        counterexample: None,
    }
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
///      is disabled), and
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
            fully_expanded: true,
        });
        let n1 = g.add_node(StateNode {
            state_id: 1,
            hash: 11,
            spec_monitor_temps: vec![Temperature::Hot],
            enabled_actors: vec![a, b],
            fair_choose_actors: Vec::new(),
            fully_expanded: true,
        });
        let n2 = g.add_node(StateNode {
            state_id: 2,
            hash: 12,
            spec_monitor_temps: vec![Temperature::Hot],
            enabled_actors: vec![a],
            fair_choose_actors: Vec::new(),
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
            },
        );

        let res = check_liveness(&g);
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
            fully_expanded: true,
        });
        let n1 = g.add_node(StateNode {
            state_id: 1,
            hash: 21,
            spec_monitor_temps: vec![Temperature::Hot],
            enabled_actors: vec![b],
            fair_choose_actors: Vec::new(),
            fully_expanded: true,
        });
        let n2 = g.add_node(StateNode {
            state_id: 2,
            hash: 22,
            spec_monitor_temps: vec![Temperature::Hot],
            enabled_actors: vec![p],
            fair_choose_actors: vec![(p, 2)],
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
            },
        );

        let res = check_liveness(&g);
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
}
