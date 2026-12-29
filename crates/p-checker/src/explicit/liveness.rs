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
    let n = graph.nodes.len();
    debug_assert_eq!(allowed.len(), n);

    let mut index = vec![u32::MAX; n];
    let mut lowlink = vec![0u32; n];
    let mut on_stack = vec![false; n];
    let mut tarjan_stack: Vec<usize> = Vec::new();
    let mut call_stack: Vec<(usize, usize)> = Vec::new();
    let mut next_index: u32 = 0;
    let mut sccs: Vec<Vec<usize>> = Vec::new();

    for start in 0..n {
        if !allowed[start] || index[start] != u32::MAX {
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
                let v = adj[*edge_idx].to;
                *edge_idx += 1;
                if !allowed[v] {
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
                    let is_nontrivial =
                        scc.len() > 1 || graph.edges[u].iter().any(|e| e.to == u && allowed[e.to]);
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
        // (i.e. `Hot` or `Warm`).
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

        let mut worklist: Vec<Vec<usize>> = tarjan_nontrivial_sccs(graph, &allowed);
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

            // 2. Strong choice fairness (`$$`):
            //    Every fair `$$` choice node `u` in `scc` MUST have all branches `0..domain_size`
            //    stay inside `scc`. Any node failing this cannot belong to any fair cycle in `scc`
            //    and is pruned, followed by Tarjan re-decomposition of the remaining subgraph.
            let mut pruned_nodes: Vec<usize> = Vec::new();
            for &u in &scc {
                let node = &graph.nodes[u];
                if node.fair_choose_actors.is_empty() {
                    continue;
                }
                let mut violates_fair_choose = false;
                for &(actor, domain_size) in &node.fair_choose_actors {
                    for branch in 0..domain_size {
                        let branch_stays_in_scc = graph.edges[u].iter().any(|e| {
                            in_scc[e.to]
                                && e.is_fair_choose
                                && e.actor == actor
                                && e.chosen_branch == Some(branch)
                        });
                        if !branch_stays_in_scc {
                            violates_fair_choose = true;
                            break;
                        }
                    }
                    if violates_fair_choose {
                        break;
                    }
                }
                if violates_fair_choose {
                    pruned_nodes.push(u);
                }
            }

            if !pruned_nodes.is_empty() {
                for &u in &pruned_nodes {
                    in_scc[u] = false;
                }
                // Re-decompose `scc \ pruned_nodes` using `in_scc` as the exact mask!
                let sub_sccs = tarjan_nontrivial_sccs(graph, &in_scc);
                for &u in &scc {
                    in_scc[u] = false;
                }
                worklist.extend(sub_sccs);
                continue;
            }

            // 3. Weak scheduling fairness:
            //    Compute the set of actors continuously enabled in ALL states of `scc`.
            //    Every such actor must execute at least one edge inside `scc`.
            let always_enabled = compute_always_enabled(graph, &scc);
            let mut executed_actors: FxHashSet<MachineInstanceId> = FxHashSet::default();
            for &u in &scc {
                for e in &graph.edges[u] {
                    if in_scc[e.to] {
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

            // 4. Fair accepting SCC found! Reconstruct concrete lasso witness (prefix + cycle).
            let witness = reconstruct_lasso(
                graph,
                mon_idx,
                *mon_id,
                mon_name,
                &scc,
                &in_scc,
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

/// Reconstructs a concrete lasso counterexample:
/// 1. Shortest BFS prefix from root `0` to the nearest `Hot` state `h` in `scc`.
/// 2. Closed cycle inside `scc` starting and ending at `h` that executes every
///    `always_enabled` actor and covers every branch of any visited fair `$$` node.
fn reconstruct_lasso(
    graph: &StateGraph,
    mon_idx: usize,
    mon_id: MachineInstanceId,
    mon_name: &str,
    scc: &[usize],
    in_scc: &[bool],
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

    // 2. Collect required fairness edges inside `scc`:
    //    - At least one edge per `always_enabled` actor.
    let mut required_edges: Vec<(usize, usize)> = Vec::new(); // (from_node, edge_index)
    for &actor in always_enabled {
        'search_actor: for &u in scc {
            for (ei, e) in graph.edges[u].iter().enumerate() {
                if in_scc[e.to] && e.actor == actor {
                    required_edges.push((u, ei));
                    break 'search_actor;
                }
            }
        }
    }

    let mut cycle_actions: Vec<StepAction> = Vec::new();
    let mut visited_fair_nodes: FxHashSet<usize> = FxHashSet::default();
    let mut cur = hot_state_id;
    let mut req_idx = 0usize;

    // Seed fair-choose edges if the starting hot node itself is a fair `$$` choice.
    enqueue_fair_choose_edges(
        graph,
        in_scc,
        cur,
        &mut visited_fair_nodes,
        &mut required_edges,
    );

    while req_idx < required_edges.len() {
        let (src, edge_i) = required_edges[req_idx];
        req_idx += 1;

        if cur != src
            && let Some(path) = bfs_path_in_scc(graph, in_scc, cur, src, false)
        {
            for (next_node, act) in path {
                cycle_actions.push(act);
                cur = next_node;
                enqueue_fair_choose_edges(
                    graph,
                    in_scc,
                    cur,
                    &mut visited_fair_nodes,
                    &mut required_edges,
                );
            }
        }

        let edge = &graph.edges[src][edge_i];
        cycle_actions.push(edge.action);
        cur = edge.to;
        enqueue_fair_choose_edges(
            graph,
            in_scc,
            cur,
            &mut visited_fair_nodes,
            &mut required_edges,
        );
    }

    // Close the loop back to `hot_state_id` (ensuring at least 1 edge in the cycle).
    let must_take_edge = cycle_actions.is_empty();
    if must_take_edge || cur != hot_state_id {
        if let Some(back) = bfs_path_in_scc(graph, in_scc, cur, hot_state_id, must_take_edge) {
            for (_, act) in back {
                cycle_actions.push(act);
            }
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

fn enqueue_fair_choose_edges(
    graph: &StateGraph,
    in_scc: &[bool],
    node_id: usize,
    visited_fair_nodes: &mut FxHashSet<usize>,
    required_edges: &mut Vec<(usize, usize)>,
) {
    let node = &graph.nodes[node_id];
    if node.fair_choose_actors.is_empty() || !visited_fair_nodes.insert(node_id) {
        return;
    }
    for &(actor, domain_size) in &node.fair_choose_actors {
        for branch in 0..domain_size {
            if let Some((ei, _)) = graph.edges[node_id].iter().enumerate().find(|(_, e)| {
                in_scc[e.to]
                    && e.is_fair_choose
                    && e.actor == actor
                    && e.chosen_branch == Some(branch)
            }) {
                required_edges.push((node_id, ei));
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

/// Shortest BFS path from `src` to `dst` staying strictly inside `in_scc`.
/// If `require_nonempty` is `true` and `src == dst`, finds the shortest non-empty cycle back to `src`.
fn bfs_path_in_scc(
    graph: &StateGraph,
    in_scc: &[bool],
    src: usize,
    dst: usize,
    require_nonempty: bool,
) -> Option<Vec<(usize, StepAction)>> {
    if src == dst && !require_nonempty {
        return Some(Vec::new());
    }

    let n = graph.nodes.len();
    let mut visited = vec![false; n];
    let mut parent: Vec<Option<(usize, StepAction)>> = vec![None; n];
    let mut queue = VecDeque::new();

    if !require_nonempty {
        visited[src] = true;
    }
    for e in &graph.edges[src] {
        if !in_scc[e.to] {
            continue;
        }
        if e.to == dst {
            return Some(vec![(dst, e.action)]);
        }
        if !visited[e.to] {
            visited[e.to] = true;
            parent[e.to] = Some((src, e.action));
            queue.push_back(e.to);
        }
    }

    while let Some(u) = queue.pop_front() {
        for e in &graph.edges[u] {
            if !in_scc[e.to] {
                continue;
            }
            if e.to == dst {
                let mut steps = vec![(dst, e.action)];
                let mut cur = u;
                while cur != src {
                    let (p, act) = parent[cur]?;
                    steps.push((cur, act));
                    cur = p;
                }
                steps.reverse();
                return Some(steps);
            }
            if !visited[e.to] {
                visited[e.to] = true;
                parent[e.to] = Some((u, e.action));
                queue.push_back(e.to);
            }
        }
    }

    None
}
