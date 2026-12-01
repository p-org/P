/-
Raft: a model of the Raft consensus protocol, and proofs of Election Safety, Log Matching,
Leader Completeness and State Machine Safety (for committed entries).

- `Examples/Raft/Model.lean`: the protocol, its invariants, and the commands that state
  obligations by hand;
- `Examples/Raft/Lemmas.lean`: the steps that carry the argument, proved by hand;
- `Examples/Raft/Transfer.lean`: a Leader's `eHeartbeatTimeout` step, for the lemma `extension`,
  by a frame transfer;
- `Examples/Raft/Steps/`: the obligations stated by hand, one file per lemma (`extension` in
  three).

`#pverify` proves the remaining obligations and assembles `Raft.safe`,
`Raft.election_safety_holds`, `Raft.log_matching_holds`, `Raft.leader_completeness_holds` and
`Raft.state_machine_safety_holds`.
-/
import Examples.Raft.Steps.Election
import Examples.Raft.Steps.Extension
import Examples.Raft.Steps.ExtensionAppend
import Examples.Raft.Steps.ExtensionSend
import Examples.Raft.Steps.Carries
import Examples.Raft.Steps.Commits
import Examples.Raft.Steps.Completeness

-- A solver proof that crush replays slowly is trusted after this budget (in thousands of
-- heartbeats).
set_option pverify.heartbeats 400000 in
#pverify Raft
