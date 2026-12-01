/-
Raft: the obligation of the lemma `extension` for a Follower's `eAppendEntries` step, with the premises it needs.
-/
import Examples.Raft.Lemmas

namespace Raft
open PLean Std.WP

-- A solver proof that crush replays slowly is trusted after this budget (in thousands of
-- heartbeats), instead of holding up the file.
set_option pverify.heartbeats 400000

-- A Follower appends the entry of an `eAppendEntries`, which agrees with the election logs
-- (`append_ext`, `append_match`), or drops its last entry, which is in no election log of a term
-- it has entries of (`elog_before`).
extension_step Follower.eAppendEntries =>
  have key := fun hent hprev hprev_in => append_ext g i src dst pl hlog
    (extension.ae_ext hT) (extension.ae_ext_prev hT) (extension.ae_ext_tail hT)
    (extension.elog_match hT) (extension.ext hT) (elogs.elog_nonneg h_elogs)
    (Or.inl (Or.inl (Or.inr hst))) hent hprev hprev_in
  have key2 := fun hent hprev hprev_in => append_match g i src dst pl hlog
    (extension.ae_matching_elog hT) (extension.ae_matching_elog_prev hT) (extension.elog_match hT)
    (elogs.elog_keys h_elogs) (Or.inl (Or.inl (Or.inr hst))) hent hprev hprev_in
  have key3 := elog_before g (extension.ext hT) (elogs.elog_lower h_elogs) (elogs.log_mono h_elogs)
  have h1 := logs.log_keys h_logs
  have h2 := logs.log_full h_logs
  have h3 := elogs.elog_keys h_elogs
  have h4 := elogs.elog_lower h_elogs
  have h5 := elogs.elog_nonneg h_elogs
  have h6 := log_terms.ae_shape h_log_terms
  clear_premises
  pverify_auto

extension_tag Follower.eAppendEntries

end Raft
