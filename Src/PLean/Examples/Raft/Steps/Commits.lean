/-
Raft: the obligations of the lemma `commits` (what a commit records, and that every election
of a later term was won with the committed entry), each with the premises it needs.
-/
import Examples.Raft.Lemmas

namespace Raft
open PLean Std.WP

commits_frame Follower.eElectionTimeout Follower.eRequestVote Follower.eRequestVoteReply
  Follower.eAppendEntries Follower.eAppendEntriesReply Follower.eReset Follower.eElected
  Follower.eCommitted
  Candidate.eElectionTimeout Candidate.eRequestVote Candidate.eAppendEntries
  Candidate.eAppendEntriesReply Candidate.eReset Candidate.eElected Candidate.eCommitted
  Leader.eHeartbeatTimeout Leader.eRequestVote Leader.eRequestVoteReply Leader.eAppendEntries
  Leader.eAppendEntriesReply Leader.eReset Leader.eElected Leader.eCommitted
  Init.entry Follower.entry Candidate.entry Leader.entry

-- A Leader's log only grows.
commits_step Leader.eClientRequest =>
  have h1 := logs.log_keys h_logs
  clear_premises
  pverify_auto

-- A Leader commits `ent` at `k`: each member of `agreeSet` acknowledged it (`commit_acks`), and
-- every election of a later term was won with it (`commit_carries`).
commits_step Leader.eAdvanceCommit =>
  have key := fun k ent hcard hk0 hent hentT => commit_carries g dst hst k
    (agreeSet (g.machines dst).fields.Server_matchIndex k) ent
    (fun x hx => defs.agree_mem h_defs _ k x hx) hcard hk0 hent hentT
    (acks.match_acked h_acks) (acks.ack_correct h_acks) (acks.ack_keys h_acks)
    (carries.elect_carries h_carries) (records.elected_quorum h_records)
    (records.elected_voters h_records)
  have key2 := fun k ent hk0 hent => commit_acks g dst hst k
    (agreeSet (g.machines dst).fields.Server_matchIndex k) ent
    (fun x hx => defs.agree_mem h_defs _ k x hx) hk0 hent
    (acks.match_acked h_acks) (acks.ack_correct h_acks) (acks.ack_keys h_acks)
  have h1 := defs.agree_mem h_defs
  have h2 := records.leader_elected h_records
  have h3 := records.elected_unique h_records
  have h4 := election_safety.unique_leader h_election_safety
  have h5 := extension.leader_extends h_extension
  have h6 := elogs.elog_lower h_elogs
  clear_premises
  pverify_auto
  all_goals witness_close

-- A Candidate that completes a majority has every entry committed in an earlier term
-- (`elect_complete`), and none was committed in its own (`no_record_at_quorum`).
commits_step Candidate.eRequestVoteReply =>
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
    (commits.commit_quorum hT) (commits.commit_agree hT) (commits.commit_card hT)
    (commits.commit_term hT) (carries.votes_from_reply h_carries)
    (carries.vote_carries h_carries) (commits.committed_in_elections hT)
    hlog hst hterm hgr hcard
  clear_premises
  pverify_auto
  all_goals witness_close

commits_tag Follower.eElectionTimeout Follower.eRequestVote Follower.eRequestVoteReply
  Follower.eAppendEntries Follower.eAppendEntriesReply Follower.eReset Follower.eElected
  Follower.eCommitted
  Candidate.eElectionTimeout Candidate.eRequestVote Candidate.eAppendEntries
  Candidate.eAppendEntriesReply Candidate.eReset Candidate.eElected Candidate.eCommitted
  Leader.eHeartbeatTimeout Leader.eRequestVote Leader.eRequestVoteReply Leader.eAppendEntries
  Leader.eAppendEntriesReply Leader.eReset Leader.eElected Leader.eCommitted
  Init.entry Follower.entry Candidate.entry Leader.entry
  Leader.eClientRequest Leader.eAdvanceCommit Candidate.eRequestVoteReply

end Raft
