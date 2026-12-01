/-
Raft: the obligations of the lemma `carries` (an acknowledged entry survives in the follower's
log and in the logs of the Candidates and Leaders it votes for), each with the premises it needs.
-/
import Examples.Raft.Lemmas

namespace Raft
open PLean Std.WP

carries_frame Follower.eRequestVoteReply Follower.eAppendEntriesReply Follower.eReset
  Follower.eElected Follower.eCommitted
  Candidate.eRequestVote Candidate.eAppendEntries Candidate.eAppendEntriesReply Candidate.eReset
  Candidate.eElected Candidate.eCommitted
  Leader.eHeartbeatTimeout Leader.eAdvanceCommit Leader.eRequestVote Leader.eRequestVoteReply
  Leader.eAppendEntries Leader.eAppendEntriesReply Leader.eReset Leader.eElected
  Leader.eCommitted
  Init.entry Follower.entry Candidate.entry Leader.entry

-- A Follower acknowledges what it holds, or drops its last entry: `truncate_lacks` gives the
-- election won without it. No vote it cast, nor election it voted in, is of a later term than
-- its acknowledgement.
carries_step Follower.eAppendEntries =>
  have key := truncate_lacks g i src dst pl hlog (extension.ae_record h_extension)
    (extension.ext h_extension) (extension.tblock h_extension) (extension.ae_elog h_extension)
    (extension.ae_elog_tail h_extension) (extension.elog_match h_extension)
    (Or.inl (Or.inl (Or.inr hst)))
  have h1 := votes.vote_term h_votes
  have h2 := records.elected_voter_term h_records
  have h3 := acks.ack_term h_acks
  have h4 := logs.log_keys h_logs
  have h5 := logs.log_full h_logs
  clear_premises
  pverify_auto
  all_goals witness_close

-- A Follower grants a vote to a Candidate whose log is at least as up to date as its own:
-- `grant_carries`.
carries_step Follower.eRequestVote =>
  have key := fun hut hok => grant_carries g i src dst pl hlog (carries.ack_survives hT)
    (elogs.log_mono h_elogs) (elogs.rv_cand_log h_elogs) (owns.entry_elected h_owns)
    (extension.ext h_extension) (elogs.elog_lower h_elogs) (extension.tblock h_extension)
    (log_matching.logs_match h_log_matching) (elogs.cand_log_lower h_elogs)
    (logs.log_full h_logs) (logs.log_keys h_logs) (log_terms.log_term_pos h_log_terms)
    (Or.inl (Or.inl (Or.inr hst))) hut hok
  clear_premises
  pverify_auto
  all_goals witness_close

-- A server that times out votes for itself: what it acknowledged is in its own log.
carries_step Follower.eElectionTimeout =>
  have h1 := elogs.vote_target_term h_elogs
  clear_premises
  pverify_auto
  all_goals witness_close

carries_step Candidate.eElectionTimeout =>
  have h1 := elogs.vote_target_term h_elogs
  clear_premises
  pverify_auto
  all_goals witness_close

-- A Candidate that completes a majority: its voters' votes carried their acknowledged entries
-- (`vote_carries`), and no election of its term has been won (`no_record_at_quorum`).
carries_step Candidate.eRequestVoteReply =>
  have key := fun hterm hgr hcard => no_record_at_quorum g i src dst pl
    (quorum.quorum_intersection h_quorum) (tally.votes_in_servers h_tally)
    (config.rvr_routing h_config) (records.elected_quorum h_records)
    (records.elected_voters h_records) (records.elected_owner h_records)
    (records.elected_disjoint h_records) (records.elected_not_candidate h_records)
    hlog hst hterm hgr hcard
  clear_premises
  pverify_auto
  all_goals witness_close

-- A Leader acknowledges its own new entry, at an index it had no entry at; it cast no vote, and
-- won no election, after its term.
carries_step Leader.eClientRequest =>
  have h1 := votes.vote_term h_votes
  have h2 := records.elected_voter_term h_records
  have h3 := logs.log_keys h_logs
  clear_premises
  pverify_auto
  all_goals witness_close

carries_tag Follower.eRequestVoteReply Follower.eAppendEntriesReply Follower.eReset
  Follower.eElected Follower.eCommitted
  Candidate.eRequestVote Candidate.eAppendEntries Candidate.eAppendEntriesReply Candidate.eReset
  Candidate.eElected Candidate.eCommitted
  Leader.eHeartbeatTimeout Leader.eAdvanceCommit Leader.eRequestVote Leader.eRequestVoteReply
  Leader.eAppendEntries Leader.eAppendEntriesReply Leader.eReset Leader.eElected
  Leader.eCommitted
  Init.entry Follower.entry Candidate.entry Leader.entry
  Follower.eAppendEntries Follower.eRequestVote Follower.eElectionTimeout
  Candidate.eElectionTimeout Candidate.eRequestVoteReply Leader.eClientRequest

end Raft
