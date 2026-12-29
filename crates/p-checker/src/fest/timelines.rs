//! Fest 4 timeline representations (`Pairwise`, `KGram`, `Causal`, `Hybrid`).
//!
//! Pure, deterministic feature extraction over schedule execution traces, producing sorted,
//! deduplicated [`TimelineFeatureSet`] hashes and canonical 64-bit timeline fingerprints for
//! `distinctSatisfyingTimelines` and MinHash novelty scoring.

use std::collections::VecDeque;

use p_vm::{ActionKind, MachineInstanceId, TransitionMeta};
use rustc_hash::FxHashMap;

use crate::bugfinding::prng::splitmix64_step;
use crate::fest::{FeedbackObserver, TimelineRepr};

// 64-bit FNV-1a constants (deterministic across platforms and runs).
const FNV_OFFSET_BASIS: u64 = 0xCBF2_9CE4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01B3;

// Domain-separation tags so Pairwise, KGram, and Causal feature spaces never collide
// (especially inside `TimelineRepr::Hybrid`).
const TAG_EVENT_TOKEN: u64 = 0x0101_0001_4556_4E54;
const TAG_PAIRWISE_UNI: u64 = 0x1111_0001_5041_4952;
const TAG_PAIRWISE_PAIR: u64 = 0x1111_0002_5041_4952;
const TAG_KGRAM: u64 = 0x2222_0001_4B47_524D;
const TAG_CAUSAL_NODE: u64 = 0x3333_0001_4341_5553;
const TAG_CAUSAL_LOCAL: u64 = 0x3333_0002_4341_5553;
const TAG_CAUSAL_SEND_DELIVER: u64 = 0x3333_0003_4341_5553;
const TAG_CAUSAL_CREATE: u64 = 0x3333_0004_4341_5553;
const TAG_CAUSAL_HB: u64 = 0x3333_0005_4341_5553;
const TAG_CAUSAL_CONC: u64 = 0x3333_0006_4341_5553;

/// Upper bound on unique tokens for exact all-pairs `O(U^2)` Pairwise enumeration.
/// Above this threshold, Pairwise falls back to adjacent + per-actor pairs to stay linear.
const MAX_EXACT_PAIRWISE_UNIQUE: usize = 512;

/// Upper bound on delivery vector-clock entries compared pairwise for transitive HB/concurrency.
const MAX_VC_DELIVERIES: usize = 256;

/// Coarse event kind recorded in a [`TimelineEvent`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimelineEventKind {
    Deliver,
    Send,
    Control,
    Choose,
    Create,
    MonitorTransition,
}

impl TimelineEventKind {
    #[inline]
    fn discriminant(self) -> u64 {
        match self {
            TimelineEventKind::Deliver => 1,
            TimelineEventKind::Send => 2,
            TimelineEventKind::Control => 3,
            TimelineEventKind::Choose => 4,
            TimelineEventKind::Create => 5,
            TimelineEventKind::MonitorTransition => 6,
        }
    }
}

/// Canonical schedule execution event consumed by [`TimelineBuilder`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TimelineEvent {
    pub actor: MachineInstanceId,
    pub kind: TimelineEventKind,
    pub event_id: Option<u32>,
    pub target: Option<MachineInstanceId>,
    pub monitor_state: Option<u32>,
}

impl TimelineEvent {
    /// Deterministic 64-bit token hash identifying this abstract schedule event.
    #[inline]
    pub fn token_hash(&self) -> u64 {
        let mut h = fnv_init(TAG_EVENT_TOKEN);
        h = fnv_mix_u64(h, self.actor.0 as u64);
        h = fnv_mix_u64(h, self.kind.discriminant());
        h = fnv_mix_opt_u32(h, self.event_id);
        h = fnv_mix_opt_u32(h, self.target.map(|t| t.0));
        h = fnv_mix_opt_u32(h, self.monitor_state);
        splitmix64_step(h)
    }
}

/// Causal ordering between two [`VectorClock`] timestamps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CausalOrder {
    HappensBefore,
    HappensAfter,
    Equal,
    Concurrent,
}

/// Sparse deterministic Lamport/Mattern vector clock keyed by actor ID (`MachineInstanceId.0`).
///
/// Entries are kept sorted by actor ID so comparisons range over the **union** of both clocks'
/// keys (never silently misreporting `this -> other` as concurrent when a key is absent from `this`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VectorClock {
    entries: Vec<(u32, u64)>,
}

impl VectorClock {
    /// Increments `actor`'s logical clock entry by 1.
    pub fn tick(&mut self, actor: MachineInstanceId) {
        let id = actor.0;
        match self.entries.binary_search_by_key(&id, |&(k, _)| k) {
            Ok(idx) => self.entries[idx].1 += 1,
            Err(idx) => self.entries.insert(idx, (id, 1)),
        }
    }

    /// Merges `other` into `self` via element-wise maximum over the union of keys.
    pub fn merge(&mut self, other: &VectorClock) {
        if other.entries.is_empty() {
            return;
        }
        let mut merged = Vec::with_capacity(self.entries.len().max(other.entries.len()));
        let mut i = 0;
        let mut j = 0;
        while i < self.entries.len() && j < other.entries.len() {
            let (ka, va) = self.entries[i];
            let (kb, vb) = other.entries[j];
            if ka < kb {
                merged.push((ka, va));
                i += 1;
            } else if kb < ka {
                merged.push((kb, vb));
                j += 1;
            } else {
                merged.push((ka, va.max(vb)));
                i += 1;
                j += 1;
            }
        }
        merged.extend_from_slice(&self.entries[i..]);
        merged.extend_from_slice(&other.entries[j..]);
        self.entries = merged;
    }

    /// Compares two vector clocks over the **union** of their actor keys.
    pub fn compare(&self, other: &VectorClock) -> CausalOrder {
        let mut le = true;
        let mut ge = true;
        let mut i = 0;
        let mut j = 0;

        while i < self.entries.len() || j < other.entries.len() {
            let (va, vb) = match (self.entries.get(i), other.entries.get(j)) {
                (Some(&(ka, a)), Some(&(kb, b))) => {
                    if ka < kb {
                        i += 1;
                        (a, 0)
                    } else if kb < ka {
                        j += 1;
                        (0, b)
                    } else {
                        i += 1;
                        j += 1;
                        (a, b)
                    }
                }
                (Some(&(_, a)), None) => {
                    i += 1;
                    (a, 0)
                }
                (None, Some(&(_, b))) => {
                    j += 1;
                    (0, b)
                }
                (None, None) => break,
            };

            if va > vb {
                le = false;
            }
            if va < vb {
                ge = false;
            }
            if !le && !ge {
                return CausalOrder::Concurrent;
            }
        }

        match (le, ge) {
            (true, true) => CausalOrder::Equal,
            (true, false) => CausalOrder::HappensBefore,
            (false, true) => CausalOrder::HappensAfter,
            (false, false) => CausalOrder::Concurrent,
        }
    }
}

/// Canonical sorted and deduplicated set of 64-bit timeline feature hashes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TimelineFeatureSet {
    features: Vec<u64>,
}

impl TimelineFeatureSet {
    /// Builds a canonical [`TimelineFeatureSet`] by sorting and deduplicating `hashes`.
    pub fn from_hashes(mut hashes: Vec<u64>) -> Self {
        hashes.sort_unstable();
        hashes.dedup();
        Self { features: hashes }
    }

    /// Returns the canonically sorted slice of unique feature hashes.
    #[inline]
    pub fn features(&self) -> &[u64] {
        &self.features
    }

    /// Number of distinct features in this timeline abstraction.
    #[inline]
    pub fn len(&self) -> usize {
        self.features.len()
    }

    /// Returns `true` if this feature set contains no features.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.features.is_empty()
    }

    /// Canonical 64-bit fingerprint of the entire feature set (for `distinctSatisfyingTimelines`).
    pub fn timeline_fingerprint(&self) -> u64 {
        let mut h = FNV_OFFSET_BASIS;
        h = fnv_mix_u64(h, self.features.len() as u64);
        for &feat in &self.features {
            h = fnv_mix_u64(h, feat);
        }
        splitmix64_step(h)
    }

    /// Computes exact Jaccard similarity `|A ∩ B| / |A ∪ B|` in `[0.0, 1.0]`.
    pub fn exact_jaccard(&self, other: &Self) -> f64 {
        if self.features.is_empty() && other.features.is_empty() {
            return 1.0;
        }
        let mut i = 0;
        let mut j = 0;
        let mut intersection = 0usize;
        while i < self.features.len() && j < other.features.len() {
            match self.features[i].cmp(&other.features[j]) {
                std::cmp::Ordering::Less => i += 1,
                std::cmp::Ordering::Greater => j += 1,
                std::cmp::Ordering::Equal => {
                    intersection += 1;
                    i += 1;
                    j += 1;
                }
            }
        }
        let union = self.features.len() + other.features.len() - intersection;
        if union == 0 {
            1.0
        } else {
            intersection as f64 / union as f64
        }
    }
}

/// Incremental timeline feature extractor supporting all 4 Fest representations.
#[derive(Debug, Clone)]
pub struct TimelineBuilder {
    repr: TimelineRepr,
    tokens: Vec<u64>,
    // Causal state (updated incrementally when `Causal` or `Hybrid` is active).
    causal_edges: Vec<u64>,
    actor_clocks: FxHashMap<MachineInstanceId, VectorClock>,
    last_actor_tok: FxHashMap<MachineInstanceId, u64>,
    pending_sends:
        FxHashMap<(MachineInstanceId, MachineInstanceId, u32), VecDeque<(u64, VectorClock)>>,
    pending_births: FxHashMap<MachineInstanceId, (u64, VectorClock)>,
    causal_deliveries: Vec<(u64, VectorClock)>,
}

impl TimelineBuilder {
    /// Creates a new builder configured for `repr`.
    pub fn new(repr: TimelineRepr) -> Self {
        Self {
            repr,
            tokens: Vec::new(),
            causal_edges: Vec::new(),
            actor_clocks: FxHashMap::default(),
            last_actor_tok: FxHashMap::default(),
            pending_sends: FxHashMap::default(),
            pending_births: FxHashMap::default(),
            causal_deliveries: Vec::new(),
        }
    }

    /// Returns the configured [`TimelineRepr`].
    #[inline]
    pub fn repr(&self) -> TimelineRepr {
        self.repr
    }

    /// Resets all accumulated per-schedule buffers while preserving allocated capacity.
    pub fn reset(&mut self) {
        self.tokens.clear();
        self.causal_edges.clear();
        self.actor_clocks.clear();
        self.last_actor_tok.clear();
        self.pending_sends.clear();
        self.pending_births.clear();
        self.causal_deliveries.clear();
    }

    #[inline]
    fn tracks_causal(&self) -> bool {
        matches!(self.repr, TimelineRepr::Causal | TimelineRepr::Hybrid)
    }

    #[inline]
    fn tracks_tokens(&self) -> bool {
        matches!(
            self.repr,
            TimelineRepr::Pairwise | TimelineRepr::KGram { .. } | TimelineRepr::Hybrid
        )
    }

    /// Records a single [`TimelineEvent`] into the builder.
    pub fn on_event(&mut self, event: TimelineEvent) {
        let tok = event.token_hash();
        if self.tracks_tokens() {
            self.tokens.push(tok);
        }
        if self.tracks_causal() {
            self.record_causal_event(event, tok);
        }
    }

    /// Records a VM step's [`TransitionMeta`] (primary action + emitted sends).
    pub fn on_step(&mut self, _step: usize, meta: &TransitionMeta) {
        let primary = match meta.kind {
            ActionKind::Deliver {
                sender,
                receiver,
                event_id,
            } => TimelineEvent {
                actor: receiver,
                kind: TimelineEventKind::Deliver,
                event_id: Some(event_id),
                target: sender,
                monitor_state: None,
            },
            ActionKind::Control => TimelineEvent {
                actor: meta.actor,
                kind: TimelineEventKind::Control,
                event_id: None,
                target: None,
                monitor_state: None,
            },
            ActionKind::Choose { bound, chosen } => TimelineEvent {
                actor: meta.actor,
                kind: TimelineEventKind::Choose,
                event_id: Some(chosen as u32),
                target: None,
                monitor_state: Some(bound as u32),
            },
            ActionKind::Create { child } => TimelineEvent {
                actor: meta.actor,
                kind: TimelineEventKind::Create,
                event_id: None,
                target: Some(child),
                monitor_state: None,
            },
        };
        self.on_event(primary);

        for &child in &meta.created {
            if !matches!(meta.kind, ActionKind::Create { child: c } if c == child) {
                self.on_event(TimelineEvent {
                    actor: meta.actor,
                    kind: TimelineEventKind::Create,
                    event_id: None,
                    target: Some(child),
                    monitor_state: None,
                });
            }
        }

        for send in &meta.sends {
            self.on_event(TimelineEvent {
                actor: meta.actor,
                kind: TimelineEventKind::Send,
                event_id: Some(send.event_id),
                target: Some(send.receiver),
                monitor_state: None,
            });
        }
    }

    /// Records an optional monitor state-transition token into the timeline.
    pub fn on_monitor_transition(
        &mut self,
        monitor: MachineInstanceId,
        event_id: Option<u32>,
        to_state: u32,
    ) {
        self.on_event(TimelineEvent {
            actor: monitor,
            kind: TimelineEventKind::MonitorTransition,
            event_id,
            target: None,
            monitor_state: Some(to_state),
        });
    }

    fn record_causal_event(&mut self, event: TimelineEvent, tok: u64) {
        self.causal_edges.push(hash_unary(TAG_CAUSAL_NODE, tok));

        let actor = event.actor;
        let birth = if self.last_actor_tok.contains_key(&actor) {
            None
        } else {
            self.pending_births.remove(&actor)
        };

        let vc = self.actor_clocks.entry(actor).or_default();
        if let Some((creator_tok, creator_vc)) = birth {
            vc.merge(&creator_vc);
            self.causal_edges
                .push(hash_pair(TAG_CAUSAL_CREATE, creator_tok, tok));
        }
        vc.tick(actor);

        if let Some(prev_tok) = self.last_actor_tok.insert(actor, tok) {
            self.causal_edges
                .push(hash_pair(TAG_CAUSAL_LOCAL, prev_tok, tok));
        }

        match event.kind {
            TimelineEventKind::Send => {
                if let (Some(receiver), Some(event_id)) = (event.target, event.event_id) {
                    let snapshot = self.actor_clocks[&actor].clone();
                    self.pending_sends
                        .entry((actor, receiver, event_id))
                        .or_default()
                        .push_back((tok, snapshot));
                }
            }
            TimelineEventKind::Deliver => {
                if let (Some(sender), Some(event_id)) = (event.target, event.event_id)
                    && let Some((send_tok, send_vc)) = self
                        .pending_sends
                        .get_mut(&(sender, actor, event_id))
                        .and_then(VecDeque::pop_front)
                {
                    if let Some(recv_vc) = self.actor_clocks.get_mut(&actor) {
                        recv_vc.merge(&send_vc);
                    }
                    self.causal_edges
                        .push(hash_pair(TAG_CAUSAL_SEND_DELIVER, send_tok, tok));
                }
                if self.causal_deliveries.len() < MAX_VC_DELIVERIES {
                    let snapshot = self.actor_clocks[&actor].clone();
                    self.causal_deliveries.push((tok, snapshot));
                }
            }
            TimelineEventKind::Create => {
                if let Some(child) = event.target {
                    let snapshot = self.actor_clocks[&actor].clone();
                    self.pending_births.insert(child, (tok, snapshot));
                }
            }
            TimelineEventKind::Control
            | TimelineEventKind::Choose
            | TimelineEventKind::MonitorTransition => {}
        }
    }

    /// Computes the canonical [`TimelineFeatureSet`] without consuming `self`.
    pub fn build(&self) -> TimelineFeatureSet {
        let mut features = Vec::new();
        match self.repr {
            TimelineRepr::Pairwise => {
                extract_pairwise(&self.tokens, &mut features);
            }
            TimelineRepr::KGram { k } => {
                extract_kgram(&self.tokens, k, &mut features);
            }
            TimelineRepr::Causal => {
                extract_causal(&self.causal_edges, &self.causal_deliveries, &mut features);
            }
            TimelineRepr::Hybrid => {
                extract_pairwise(&self.tokens, &mut features);
                extract_causal(&self.causal_edges, &self.causal_deliveries, &mut features);
            }
        }
        TimelineFeatureSet::from_hashes(features)
    }

    /// Consumes `self` and returns the canonical [`TimelineFeatureSet`].
    pub fn finish(self) -> TimelineFeatureSet {
        self.build()
    }
}

impl FeedbackObserver for TimelineBuilder {
    fn on_schedule_start(&mut self, _schedule_idx: usize) {
        self.reset();
    }

    fn on_step(&mut self, step: usize, meta: &TransitionMeta) {
        TimelineBuilder::on_step(self, step, meta);
    }

    fn on_schedule_end(&mut self, _schedule_idx: usize) {}
}

/// Extracts exact pairwise precedence features `(tok_i, tok_j)` for all `i < j` (plus unigrams).
///
/// Runs in `O(N + U^2)` using `(first_pos, last_pos)` intervals per unique token (`U <= 512`),
/// falling back to adjacent pairs if `U > 512` to bound worst-case time.
fn extract_pairwise(tokens: &[u64], out: &mut Vec<u64>) {
    if tokens.is_empty() {
        return;
    }

    let mut positions: FxHashMap<u64, (usize, usize)> = FxHashMap::default();
    let mut unique: Vec<u64> = Vec::new();
    for (idx, &tok) in tokens.iter().enumerate() {
        positions
            .entry(tok)
            .and_modify(|(_, last)| *last = idx)
            .or_insert_with(|| {
                unique.push(tok);
                (idx, idx)
            });
    }

    // Always emit unigram tokens so 1-step traces are distinct and saturation on `ABBA` vs `BAAB`
    // is preserved (both have identical unigram and ordered-pair sets).
    for &tok in &unique {
        out.push(hash_unary(TAG_PAIRWISE_UNI, tok));
    }

    if unique.len() <= MAX_EXACT_PAIRWISE_UNIQUE {
        // Theorem: `(a, b)` occurs at some `i < j` iff `first_pos[a] < last_pos[b]`.
        for &a in &unique {
            let first_a = positions[&a].0;
            for &b in &unique {
                let last_b = positions[&b].1;
                if first_a < last_b {
                    out.push(hash_pair(TAG_PAIRWISE_PAIR, a, b));
                }
            }
        }
    } else {
        for win in tokens.windows(2) {
            out.push(hash_pair(TAG_PAIRWISE_PAIR, win[0], win[1]));
        }
    }
}

/// Extracts overlapping contiguous k-grams `(tok_i, ..., tok_{i+k-1})` (`k` clamped `>= 1`).
///
/// For short traces with `0 < tokens.len() < k`, hashes the entire sequence as a single prefix
/// feature so short traces still retain order sensitivity.
fn extract_kgram(tokens: &[u64], k: usize, out: &mut Vec<u64>) {
    if tokens.is_empty() {
        return;
    }
    let k = k.max(1);
    if tokens.len() < k {
        out.push(hash_slice(TAG_KGRAM, tokens));
        return;
    }
    for win in tokens.windows(k) {
        out.push(hash_slice(TAG_KGRAM, win));
    }
}

/// Combines direct causal edges (node, actor-local, send->deliver, create) with transitive
/// vector-clock happens-before and concurrency features across deliveries.
fn extract_causal(edges: &[u64], deliveries: &[(u64, VectorClock)], out: &mut Vec<u64>) {
    out.extend_from_slice(edges);

    for i in 0..deliveries.len() {
        let (tok_a, vc_a) = &deliveries[i];
        for (tok_b, vc_b) in &deliveries[(i + 1)..] {
            match vc_a.compare(vc_b) {
                CausalOrder::HappensBefore => {
                    out.push(hash_pair(TAG_CAUSAL_HB, *tok_a, *tok_b));
                }
                CausalOrder::HappensAfter => {
                    out.push(hash_pair(TAG_CAUSAL_HB, *tok_b, *tok_a));
                }
                CausalOrder::Concurrent => {
                    let (lo, hi) = if tok_a <= tok_b {
                        (*tok_a, *tok_b)
                    } else {
                        (*tok_b, *tok_a)
                    };
                    out.push(hash_pair(TAG_CAUSAL_CONC, lo, hi));
                }
                CausalOrder::Equal => {}
            }
        }
    }
}

#[inline]
fn fnv_init(tag: u64) -> u64 {
    fnv_mix_u64(FNV_OFFSET_BASIS, tag)
}

#[inline]
fn fnv_mix_u64(mut h: u64, val: u64) -> u64 {
    for byte in val.to_le_bytes() {
        h ^= byte as u64;
        h = h.wrapping_mul(FNV_PRIME);
    }
    h
}

#[inline]
fn fnv_mix_opt_u32(h: u64, opt: Option<u32>) -> u64 {
    match opt {
        Some(v) => fnv_mix_u64(fnv_mix_u64(h, 1), v as u64),
        None => fnv_mix_u64(h, 0),
    }
}

#[inline]
fn hash_unary(tag: u64, a: u64) -> u64 {
    splitmix64_step(fnv_mix_u64(fnv_init(tag), a))
}

#[inline]
fn hash_pair(tag: u64, a: u64, b: u64) -> u64 {
    let mut h = fnv_init(tag);
    h = fnv_mix_u64(h, a);
    h = fnv_mix_u64(h, b);
    splitmix64_step(h)
}

#[inline]
fn hash_slice(tag: u64, items: &[u64]) -> u64 {
    let mut h = fnv_init(tag);
    h = fnv_mix_u64(h, items.len() as u64);
    for &item in items {
        h = fnv_mix_u64(h, item);
    }
    splitmix64_step(h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vector_clock_compares_over_union_of_keys() {
        let mut a = VectorClock::default();
        let mut b = VectorClock::default();
        a.tick(MachineInstanceId(1));
        b.tick(MachineInstanceId(1));
        b.tick(MachineInstanceId(2));
        // `a` lacks key `2`, so `a < b` (must NOT be misreported as Concurrent).
        assert_eq!(a.compare(&b), CausalOrder::HappensBefore);
        assert_eq!(b.compare(&a), CausalOrder::HappensAfter);

        let mut c = VectorClock::default();
        c.tick(MachineInstanceId(3));
        assert_eq!(a.compare(&c), CausalOrder::Concurrent);
    }

    #[test]
    fn kgram_distinguishes_abba_vs_baab_where_pairwise_saturates() {
        let m = MachineInstanceId(1);
        let ev_a = TimelineEvent {
            actor: m,
            kind: TimelineEventKind::Deliver,
            event_id: Some(10),
            target: None,
            monitor_state: None,
        };
        let ev_b = TimelineEvent {
            actor: m,
            kind: TimelineEventKind::Deliver,
            event_id: Some(20),
            target: None,
            monitor_state: None,
        };

        let run = |repr: TimelineRepr, seq: &[TimelineEvent]| {
            let mut b = TimelineBuilder::new(repr);
            for &e in seq {
                b.on_event(e);
            }
            b.finish()
        };

        let abba = [ev_a, ev_b, ev_b, ev_a];
        let baab = [ev_b, ev_a, ev_a, ev_b];

        // Pairwise saturates on ABBA vs BAAB (same ordered pair set).
        assert_eq!(
            run(TimelineRepr::Pairwise, &abba).timeline_fingerprint(),
            run(TimelineRepr::Pairwise, &baab).timeline_fingerprint()
        );
        // KGram(3) distinguishes them.
        assert_ne!(
            run(TimelineRepr::KGram { k: 3 }, &abba).timeline_fingerprint(),
            run(TimelineRepr::KGram { k: 3 }, &baab).timeline_fingerprint()
        );
    }
}
