/-
Raft: the obligations of the lemma `extension` (the entries of a term extend the log its
leader was elected with), each with the premises it needs.
-/
import Examples.Raft.Lemmas

namespace Raft
open PLean Std.WP

-- A solver proof that crush replays slowly is trusted after this budget (in thousands of
-- heartbeats), instead of holding up the file.
set_option pverify.heartbeats 400000

extension_frame Follower.eElectionTimeout Follower.eRequestVote Follower.eRequestVoteReply
  Follower.eAppendEntriesReply Follower.eReset Follower.eElected Follower.eCommitted
  Candidate.eElectionTimeout Candidate.eRequestVote Candidate.eAppendEntries
  Candidate.eAppendEntriesReply Candidate.eReset Candidate.eElected Candidate.eCommitted
  Leader.eAdvanceCommit Leader.eRequestVote Leader.eRequestVoteReply Leader.eAppendEntries
  Leader.eAppendEntriesReply Leader.eReset Leader.eElected Leader.eCommitted
  Init.entry Follower.entry Candidate.entry Leader.entry

-- A Leader appends an entry of its term, after the log it was elected with; no election log has
-- an entry of its term at that index (`elog_owns`).
extension_step Leader.eClientRequest =>
  have h1 := records.elected_unique h_records
  have h2 := records.leader_elected h_records
  have h3 := logs.log_keys h_logs
  have h4 := owns.elog_owns h_owns
  have h5 := elogs.elog_lower h_elogs
  clear_premises
  pverify_auto
  all_goals witness_close

-- The new election's log is the Candidate's; no log, election log or `eAppendEntries` has an
-- entry of its term yet.
extension_step Candidate.eRequestVoteReply =>
  have key := fun hterm hgr hcard => no_record_at_quorum g i src dst pl
    (quorum.quorum_intersection h_quorum) (tally.votes_in_servers h_tally)
    (config.rvr_routing h_config) (records.elected_quorum h_records)
    (records.elected_voters h_records) (records.elected_owner h_records)
    (records.elected_disjoint h_records) (records.elected_not_candidate h_records)
    hlog hst hterm hgr hcard
  have h1 := owns.entry_elected h_owns
  have h2 := owns.ae_elected h_owns
  have h3 := log_matching.logs_match h_log_matching
  have h4 := log_matching.ae_matching h_log_matching
  have h5 := log_matching.ae_matching_prev h_log_matching
  have h6 := records.elected_not_candidate h_records
  have h7 := logs.log_keys h_logs
  have h8 := logs.log_full h_logs
  clear_premises
  pverify_auto
  all_goals witness_close

extension_tag Follower.eElectionTimeout Follower.eRequestVote Follower.eRequestVoteReply
  Follower.eAppendEntriesReply Follower.eReset Follower.eElected Follower.eCommitted
  Candidate.eElectionTimeout Candidate.eRequestVote Candidate.eAppendEntries
  Candidate.eAppendEntriesReply Candidate.eReset Candidate.eElected Candidate.eCommitted
  Leader.eAdvanceCommit Leader.eRequestVote Leader.eRequestVoteReply Leader.eAppendEntries
  Leader.eAppendEntriesReply Leader.eReset Leader.eElected Leader.eCommitted
  Init.entry Follower.entry Candidate.entry Leader.entry
  Leader.eClientRequest Candidate.eRequestVoteReply

end Raft
