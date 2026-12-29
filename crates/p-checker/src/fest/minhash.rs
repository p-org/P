//! Fest MinHash novelty corpus & Jaccard similarity estimation.
//!
//! Uses a fixed-width 64-lane Carter-Wegman universal linear hash family modulo the Mersenne
//! prime `2^61 - 1` (zero external dependencies, zero heap allocations per signature).

use rustc_hash::FxHashSet;

use crate::fest::timelines::TimelineFeatureSet;

/// Number of independent MinHash permutation lanes.
pub const NUM_PERMS: usize = 64;

/// Mersenne prime `2^61 - 1` for unbiased 2-universal linear hashing.
const MERSENNE_PRIME: u64 = (1u64 << 61) - 1;

/// Maximum number of MinHash signatures retained for linear novelty scans.
/// Exact `timeline_fingerprint` deduplication remains unbounded.
const DEFAULT_MAX_SIGNATURES: usize = 2048;

const fn const_splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Compile-time deterministic `(a_i, b_i)` coefficients in `[1, p-1] x [0, p-1]`.
const PERM_COEFFS: [(u64, u64); NUM_PERMS] = {
    let mut table = [(1u64, 0u64); NUM_PERMS];
    let mut seed = 0x517C_C1B7_2722_0A95_u64;
    let mut i = 0;
    while i < NUM_PERMS {
        seed = const_splitmix64(seed);
        let a = 1 + (seed % (MERSENNE_PRIME - 1));
        seed = const_splitmix64(seed);
        let b = seed % MERSENNE_PRIME;
        table[i] = (a, b);
        i += 1;
    }
    table
};

/// Evaluates a deterministic bijective-mixed universal hash `((a * mix(x ^ a)) + b) mod (2^61 - 1)`.
#[inline]
fn eval_universal_hash(x: u64, a: u64, b: u64) -> u64 {
    let mixed = const_splitmix64(x ^ a);
    let mut xm = (mixed & MERSENNE_PRIME) + (mixed >> 61);
    if xm >= MERSENNE_PRIME {
        xm -= MERSENNE_PRIME;
    }
    let p = MERSENNE_PRIME as u128;
    let prod = (a as u128) * (xm as u128) + (b as u128);
    let r = (prod & p) + (prod >> 61);
    let r = (r & p) + (r >> 61);
    let r = if r >= p { r - p } else { r };
    r as u64
}

/// Fixed-width 64-lane MinHash signature for fast Jaccard similarity estimation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MinHashSignature {
    lanes: [u64; NUM_PERMS],
}

impl MinHashSignature {
    /// Computes the [`MinHashSignature`] of a [`TimelineFeatureSet`].
    ///
    /// Empty feature sets receive the sentinel signature `[u64::MAX; NUM_PERMS]`.
    pub fn from_features(features: &TimelineFeatureSet) -> Self {
        let mut lanes = [u64::MAX; NUM_PERMS];
        for &feat in features.features() {
            for (lane, &(a, b)) in lanes.iter_mut().zip(PERM_COEFFS.iter()) {
                let h = eval_universal_hash(feat, a, b);
                if h < *lane {
                    *lane = h;
                }
            }
        }
        Self { lanes }
    }

    /// Returns the raw 64-lane signature values.
    #[inline]
    pub fn lanes(&self) -> &[u64; NUM_PERMS] {
        &self.lanes
    }

    /// Estimates the Jaccard similarity `|A ∩ B| / |A ∪ B|` in `[0.0, 1.0]`.
    #[inline]
    pub fn jaccard_estimate(&self, other: &Self) -> f64 {
        let mut matches = 0usize;
        for (a, b) in self.lanes.iter().zip(other.lanes.iter()) {
            if a == b {
                matches += 1;
            }
        }
        matches as f64 / NUM_PERMS as f64
    }
}

/// Corpus of explored schedule timelines tracking exact fingerprints and MinHash novelty scores.
#[derive(Debug, Clone)]
pub struct NoveltyCorpus {
    signatures: Vec<MinHashSignature>,
    fingerprints: FxHashSet<u64>,
    max_signatures: usize,
    replace_cursor: usize,
}

impl Default for NoveltyCorpus {
    fn default() -> Self {
        Self::new()
    }
}

impl NoveltyCorpus {
    /// Creates an empty [`NoveltyCorpus`] with the default signature retention bound.
    pub fn new() -> Self {
        Self::with_max_signatures(DEFAULT_MAX_SIGNATURES)
    }

    /// Creates an empty [`NoveltyCorpus`] retaining up to `max_signatures` MinHash entries.
    pub fn with_max_signatures(max_signatures: usize) -> Self {
        Self {
            signatures: Vec::new(),
            fingerprints: FxHashSet::default(),
            max_signatures: max_signatures.max(1),
            replace_cursor: 0,
        }
    }

    /// Computes novelty score `1.0 - max_jaccard_similarity_in_corpus` in `[0.0, 1.0]`.
    ///
    /// Returns `1.0` when the corpus is empty.
    pub fn novelty_score(&self, sig: &MinHashSignature) -> f64 {
        if self.signatures.is_empty() {
            return 1.0;
        }
        let max_sim = self
            .signatures
            .iter()
            .map(|seen| seen.jaccard_estimate(sig))
            .fold(0.0_f64, f64::max);
        (1.0 - max_sim).clamp(0.0, 1.0)
    }

    /// Inserts `features` into the corpus, returning `(is_new_exact_timeline, novelty_score)`.
    ///
    /// Repeated timelines (matching an already-seen `timeline_fingerprint`) return `(false, 0.0)`.
    pub fn insert(&mut self, features: &TimelineFeatureSet) -> (bool, f64) {
        let fp = features.timeline_fingerprint();
        if !self.fingerprints.insert(fp) {
            return (false, 0.0);
        }

        let sig = MinHashSignature::from_features(features);
        let novelty = self.novelty_score(&sig);

        if self.signatures.len() < self.max_signatures {
            self.signatures.push(sig);
        } else {
            self.signatures[self.replace_cursor] = sig;
            self.replace_cursor = (self.replace_cursor + 1) % self.max_signatures;
        }

        (true, novelty)
    }

    /// Number of distinct exact timelines observed so far.
    #[inline]
    pub fn distinct_timelines(&self) -> usize {
        self.fingerprints.len()
    }

    /// Returns `true` if `fingerprint` has already been seen.
    #[inline]
    pub fn contains_fingerprint(&self, fingerprint: u64) -> bool {
        self.fingerprints.contains(&fingerprint)
    }

    /// Returns `true` if no timelines have been inserted yet.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.fingerprints.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_and_identical_signatures() {
        let empty = TimelineFeatureSet::default();
        let non_empty = TimelineFeatureSet::from_hashes(vec![10, 20, 30]);
        let sig_empty = MinHashSignature::from_features(&empty);
        let sig_non_empty = MinHashSignature::from_features(&non_empty);

        assert_eq!(sig_empty.jaccard_estimate(&sig_empty), 1.0);
        assert_eq!(sig_empty.jaccard_estimate(&sig_non_empty), 0.0);
        assert_eq!(sig_non_empty.jaccard_estimate(&sig_non_empty), 1.0);
    }

    #[test]
    fn novelty_corpus_tracks_repeats_and_new_timelines() {
        let mut corpus = NoveltyCorpus::new();
        let a = TimelineFeatureSet::from_hashes((1..=100).collect());
        let b = TimelineFeatureSet::from_hashes((1001..=1100).collect());

        let (is_new_a, score_a) = corpus.insert(&a);
        assert!(is_new_a);
        assert_eq!(score_a, 1.0);

        let (is_new_a2, score_a2) = corpus.insert(&a);
        assert!(!is_new_a2);
        assert_eq!(score_a2, 0.0);

        let (is_new_b, score_b) = corpus.insert(&b);
        assert!(is_new_b);
        assert!(
            score_b > 0.85,
            "expected disjoint novelty > 0.85, got {score_b}"
        );
        assert_eq!(corpus.distinct_timelines(), 2);
    }
}
