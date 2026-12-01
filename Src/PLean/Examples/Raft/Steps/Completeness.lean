/-
Raft: the obligations of the theorems `leader_completeness` and `state_machine_safety`, each
with the premises it needs.
-/
import Examples.Raft.Lemmas

namespace Raft
open PLean Std.WP

leader_completeness_frame Follower.eElectionTimeout Follower.eRequestVote
  Follower.eRequestVoteReply Follower.eAppendEntries Follower.eAppendEntriesReply Follower.eReset
  Follower.eElected Follower.eCommitted
  Candidate.eElectionTimeout Candidate.eRequestVote Candidate.eAppendEntries
  Candidate.eAppendEntriesReply Candidate.eReset Candidate.eElected Candidate.eCommitted
  Leader.eHeartbeatTimeout Leader.eRequestVote Leader.eRequestVoteReply Leader.eAppendEntries
  Leader.eAppendEntriesReply Leader.eReset Leader.eElected Leader.eCommitted
  Init.entry Follower.entry Candidate.entry Leader.entry

-- A Leader's log only grows.
leader_completeness_step Leader.eClientRequest =>
  have h1 := logs.log_keys h_logs
  clear_premises
  pverify_auto

-- A new commit: the Leader of a later term was elected with the entry (`commit_carries`), and
-- its log extends the log it was elected with.
leader_completeness_step Leader.eAdvanceCommit =>
  have key := fun k ent hcard hk0 hent hentT => commit_carries g dst hst k
    (agreeSet (g.machines dst).fields.Server_matchIndex k) ent
    (fun x hx => defs.agree_mem h_defs _ k x hx) hcard hk0 hent hentT
    (acks.match_acked h_acks) (acks.ack_correct h_acks) (acks.ack_keys h_acks)
    (carries.elect_carries h_carries) (records.elected_quorum h_records)
    (records.elected_voters h_records)
  have h1 := election_safety.unique_leader h_election_safety
  have h2 := records.leader_elected h_records
  have h3 := extension.leader_extends h_extension
  clear_premises
  pverify_auto
  all_goals witness_close

-- A new Leader: it has every entry committed in an earlier term (`elect_complete`), and none was
-- committed in its own (`no_record_at_quorum`).
leader_completeness_step Candidate.eRequestVoteReply =>
  have key := fun hterm hgr hcard => no_record_at_quorum g i src dst pl
    (quorum.quorum_intersection h_quorum) (tally.votes_in_servers h_tally)
    (config.rvr_routing h_config) (records.elected_quorum h_records)
    (records.elected_voters h_records) (records.elected_owner h_records)
    (records.elected_disjoint h_records) (records.elected_not_candidate h_records)
    hlog hst hterm hgr hcard
  have key2 := fun hterm hgr hcard => elect_complete g i src dst pl
    (quorum.quorum_intersection h_quorum) (tally.votes_in_servers h_tally)
    (config.rvr_routing h_config) (records.elected_quorum h_records)
    (records.elected_voters h_records) (records.elected_owner h_records)
    (records.elected_disjoint h_records) (records.elected_not_candidate h_records)
    (commits.commit_quorum h_commits) (commits.commit_agree h_commits)
    (commits.commit_card h_commits) (commits.commit_term h_commits)
    (carries.votes_from_reply h_carries) (carries.vote_carries h_carries)
    (commits.committed_in_elections h_commits) hlog hst hterm hgr hcard
  have h1 := commits.commit_record h_commits
  clear_premises
  pverify_auto
  all_goals witness_close

state_machine_safety_frame Follower.eElectionTimeout Follower.eRequestVote
  Follower.eRequestVoteReply Follower.eAppendEntries Follower.eAppendEntriesReply Follower.eReset
  Follower.eElected Follower.eCommitted
  Candidate.eElectionTimeout Candidate.eRequestVote Candidate.eRequestVoteReply
  Candidate.eAppendEntries Candidate.eAppendEntriesReply Candidate.eReset Candidate.eElected
  Candidate.eCommitted
  Leader.eHeartbeatTimeout Leader.eClientRequest Leader.eRequestVote Leader.eRequestVoteReply
  Leader.eAppendEntries Leader.eAppendEntriesReply Leader.eReset Leader.eElected
  Leader.eCommitted
  Init.entry Follower.entry Candidate.entry Leader.entry

-- A new commit at `k`: an earlier commit at `k` of an earlier or the same term is in the
-- Leader's log there; one of a later term would contradict `commit_carries` (an election log
-- holds only entries of earlier terms).
state_machine_safety_step Leader.eAdvanceCommit =>
  have key := fun k ent hcard hk0 hent hentT => commit_carries g dst hst k
    (agreeSet (g.machines dst).fields.Server_matchIndex k) ent
    (fun x hx => defs.agree_mem h_defs _ k x hx) hcard hk0 hent hentT
    (acks.match_acked h_acks) (acks.ack_correct h_acks) (acks.ack_keys h_acks)
    (carries.elect_carries h_carries) (records.elected_quorum h_records)
    (records.elected_voters h_records)
  have h1 := leader_completeness.leader_complete h_leader_completeness
  have h2 := commits.commit_leader h_commits
  have h3 := commits.commit_record h_commits
  have h4 := commits.commit_not_in_elog h_commits
  clear_premises
  pverify_auto
  all_goals witness_close

leader_completeness_tag Follower.eElectionTimeout Follower.eRequestVote
  Follower.eRequestVoteReply Follower.eAppendEntries Follower.eAppendEntriesReply Follower.eReset
  Follower.eElected Follower.eCommitted
  Candidate.eElectionTimeout Candidate.eRequestVote Candidate.eAppendEntries
  Candidate.eAppendEntriesReply Candidate.eReset Candidate.eElected Candidate.eCommitted
  Leader.eHeartbeatTimeout Leader.eRequestVote Leader.eRequestVoteReply Leader.eAppendEntries
  Leader.eAppendEntriesReply Leader.eReset Leader.eElected Leader.eCommitted
  Init.entry Follower.entry Candidate.entry Leader.entry
  Leader.eClientRequest Leader.eAdvanceCommit Candidate.eRequestVoteReply

state_machine_safety_tag Follower.eElectionTimeout Follower.eRequestVote
  Follower.eRequestVoteReply Follower.eAppendEntries Follower.eAppendEntriesReply Follower.eReset
  Follower.eElected Follower.eCommitted
  Candidate.eElectionTimeout Candidate.eRequestVote Candidate.eRequestVoteReply
  Candidate.eAppendEntries Candidate.eAppendEntriesReply Candidate.eReset Candidate.eElected
  Candidate.eCommitted
  Leader.eHeartbeatTimeout Leader.eClientRequest Leader.eRequestVote Leader.eRequestVoteReply
  Leader.eAppendEntries Leader.eAppendEntriesReply Leader.eReset Leader.eElected
  Leader.eCommitted
  Init.entry Follower.entry Candidate.entry Leader.entry Leader.eAdvanceCommit

end Raft
