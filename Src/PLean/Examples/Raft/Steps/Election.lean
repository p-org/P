/-
Raft: the step in which a Candidate completes a majority, for the lemmas about elections won
(`records`) and about the entries of a Leader's term (`owns`).
-/
import Examples.Raft.Lemmas

namespace Raft
open PLean Std.WP

-- No election of the Candidate's term has been won (`no_record_at_quorum`); the record it sends
-- is the witness of `leader_elected`.
records_step Candidate.eRequestVoteReply =>
  have key := fun hterm hgr hcard => no_record_at_quorum g i src dst pl
    (quorum.quorum_intersection h_quorum) (tally.votes_in_servers h_tally)
    (config.rvr_routing h_config) (records.elected_quorum hT) (records.elected_voters hT)
    (records.elected_owner hT) (records.elected_disjoint hT) (records.elected_not_candidate hT)
    hlog hst hterm hgr hcard
  have hv := h_votes
  have ht := h_tally
  have h1 := config.rvr_routing h_config
  clear_premises
  pverify_auto
  all_goals witness_close

-- No entry of the new Leader's term exists anywhere: there would be an election of that term.
owns_step Candidate.eRequestVoteReply =>
  have key := fun hterm hgr hcard => no_record_at_quorum g i src dst pl
    (quorum.quorum_intersection h_quorum) (tally.votes_in_servers h_tally)
    (config.rvr_routing h_config) (records.elected_quorum h_records)
    (records.elected_voters h_records) (records.elected_owner h_records)
    (records.elected_disjoint h_records) (records.elected_not_candidate h_records)
    hlog hst hterm hgr hcard
  clear_premises
  pverify_auto
  all_goals witness_close

records_tag Candidate.eRequestVoteReply
owns_tag Candidate.eRequestVoteReply

end Raft
