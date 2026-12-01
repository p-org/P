/-
Raft: a PLean model of the Raft consensus protocol, after P's
[`Tutorial/6_Raft`](../../../../Tutorial/6_Raft/PSrc/Server.p) and the TLA+ specification
`raft.tla` (as translated to Veil), with proofs of the safety properties of the Raft paper's
Figure 3:

- Election Safety (`election_safety`): at most one Leader per term;
- Log Matching (`log_matching`): two logs with entries of the same term at an index agree on
  every entry up to it;
- Leader Completeness (`leader_completeness`): an entry committed in a term is, at the same
  index, in the log of the Leader of every later term (and so, by Log Matching, is every entry
  before it);
- State Machine Safety (`state_machine_safety`), for the entries Leaders commit: no two
  different entries are committed at the same index.

P's fifth safety specification, `SafetySynchronization`, is about the key-value store its
clients use; this model has no clients or store, so it is not stated.

## The model

The cluster is `servers`; a quorum is a strict majority of it. A `Server` is a `Follower`, a
`Candidate` or a `Leader`, with TLA+'s variables: `currentTerm`, `votedFor`, `log` (a map from
the indices `0 … len - 1` to entries `(term, val)`), `commitIndex`, `votesGranted`, `nextIndex`
and `matchIndex`. Indices follow P: from `0`, with `-1` for none.

TLA+'s spontaneous actions are triggers that each Server sends itself when it starts and sends
again whenever it handles one: `eElectionTimeout` (Timeout, then RequestVote to every other
server), `eHeartbeatTimeout` (AppendEntries to one server), `eClientRequest`, `eAdvanceCommit`
and `eReset` (Restart). A state defers the triggers it does not act on. Messages are delivered
in any order, once; one that is never delivered is lost.

Where this model differs from TLA+, it drops behaviours or adds ones TLA+ allows:
- A Candidate votes for itself when it times out, with an `eRequestVoteReply` to itself.
- A Candidate or Leader that sees a higher term (and a Candidate that sees an `eAppendEntries`
  of its own term) steps down and drops the message: TLA+'s UpdateTerm, then DropMessage. A
  Candidate or Leader refuses a vote in its own term.
- A Follower that finds a conflicting entry drops its last entry and the message (TLA+ keeps
  the message, to drop the next one; here the Leader sends it again).
- AdvanceCommit commits any index of the Leader's term that a majority has acknowledged, not
  only the highest.
- A Follower's `commitIndex` follows the Leader's, up to the last entry the message checked
  (the Raft paper's rule; TLA+ leaves it unchanged).
- A Leader acknowledges its own new entries, with an `eAppendEntriesReply` to itself, so that
  its `matchIndex` counts it (TLA+'s `Agree` adds the Leader).
- Values of new entries are arbitrary (`choose`), not a counter.

Ghost state, read only by invariants: `eElected` records an election won (term, voters, and
`elog`, the winner's log: TLA+'s `elections`), `eCommitted` a commit (term, index, entry, and
the majority that acknowledged it), and each acknowledgement carries the follower's log
(`alog`).

## The proof

Election Safety. A Server grants one vote per term (`votes`), and a Candidate counts votes of
its term only (`tally`). Two Leaders of a term would hold two majorities of votes, which share a
voter. Each election won is recorded (`records`); no election of a term is won twice.

Log Matching. An `eAppendEntries` agrees with every log at its index and the one before
(`ae_matching`, `ae_matching_prev`); a Follower appends an entry only after the entry `m`
checked. A Leader owns the entries of its term (`owns`): every entry of its term, in any log
or message, is in its log at the same index, since none existed when it was elected (an entry's
term had an election won, `entry_elected`, and the Leader's own election was the first of its
term).

Leader Completeness. Raft's argument is by induction on terms: the first Leader of a later term
without a committed entry would have been elected by a voter that acknowledged the entry, and
that voter's log was at most as up to date as the Leader's. The invariants follow it through
history, with the logs recorded at elections (`elog`) and at acknowledgements (`alog`):
- the entries of a term extend the log its leader was elected with (`extension`);
- an entry acknowledged in a term stays in the follower's log, and is in the log of every
  Candidate and Leader it votes for afterwards, unless an election in between was won without
  it (`carries`: `ack_survives`, `vote_carries`, `elect_carries`);
- every election of a later term than a commit was won with the committed entry
  (`committed_in_elections`).

Lemmas about one world prove the steps that carry the argument (`Examples/Raft/Lemmas.lean`):
- `no_record_at_quorum`: a Candidate that completes a majority, in a term no election of which
  has been won (two majorities share a voter, who votes once per term);
- `grant_carries`: a vote granted to a Candidate whose log is at least as up to date carries the
  voter's acknowledged entries (the cases of Raft's up-to-date check);
- `commit_carries`: a commit, by induction on the terms of the elections after it, through the
  voter that both acknowledged the entry and voted;
- `elect_complete`: a new Leader holds every committed entry;
- `truncate_lacks`, `append_ext`, `append_match`, `send_ext`, `elog_before`: what a Follower that
  appends or drops an entry, and a Leader that sends one, do to the election logs.

State Machine Safety follows from Leader Completeness and from the commit step: a commit at the
same index in a later term would contradict `commit_carries`.

Two majorities share a member by `PSet.quorum_intersect` (`base_quorum`). Goals that a message
was sent, which the solvers prove but crush cannot replay, are closed by `witness_close`.
-/
import PLean

open PLean

pmodule Raft

  system s

  type tEntry = (term : Int, val : Int)

  type tRequestVote        = (candidate : PLean.MachineRef, term : Int, lastLogIndex : Int,
                              lastLogTerm : Int)
  type tRequestVoteReply   = (voter : PLean.MachineRef, term : Int, granted : Bool)
  type tAppendEntries      = (leader : PLean.MachineRef, term : Int, prevLogIndex : Int,
                              prevLogTerm : Int, hasEntry : Bool, ent : tEntry,
                              leaderCommit : Int)
  type tAppendEntriesReply = (follower : PLean.MachineRef, term : Int, success : Bool,
                              matchIndex : Int, alog : map[Int, tEntry])
  type tElected            = (leader : PLean.MachineRef, term : Int,
                              voters : set[PLean.MachineRef], elog : map[Int, tEntry])
  type tCommitted          = (leader : PLean.MachineRef, term : Int, index : Int, ent : tEntry,
                              agree : set[PLean.MachineRef])

  event eRequestVote        : tRequestVote
  event eRequestVoteReply   : tRequestVoteReply
  event eAppendEntries      : tAppendEntries
  event eAppendEntriesReply : tAppendEntriesReply
  event eElectionTimeout
  event eHeartbeatTimeout
  event eClientRequest
  event eAdvanceCommit
  event eReset
  event eElected            : tElected
  event eCommitted          : tCommitted

  function servers : set[PLean.MachineRef]

  -- The servers whose `matchIndex` is at least `k` (TLA+'s `Agree`, which also counts the
  -- Leader: here the Leader acknowledges its own entries). Solvers take it as an atom, with
  -- its membership fact (`agree_mem`).
  function agreeSet (mi : map[PLean.MachineRef, Int]) (k : Int) : set[PLean.MachineRef] =
    (servers.support.filter (fun x =>
        match mi[x]? with
        | some v => decide (k ≤ v)
        | none => false)).foldr (fun x q => PLean.PSet.add q x) PLean.PSet.empty

  -- The term of a log's last entry (`0` for an empty log). Solvers take it as an atom, with
  -- its two defining equations (`last_term_some`, `last_term_none`).
  function lastTermOf (lg : map[Int, tEntry]) (n : Int) : Int =
    match lg[n - 1]? with
    | some y => y.term
    | none => 0

  machine Server {
    var currentTerm  : Int
    var votedFor     : PLean.MachineRef
    var log          : map[Int, tEntry]
    var len          : Int
    var commitIndex  : Int
    var votesGranted : set[PLean.MachineRef]
    var nextIndex    : map[PLean.MachineRef, Int]
    var matchIndex   : map[PLean.MachineRef, Int]

    start state Init {
      entry {
        send this.ref, eElectionTimeout
        send this.ref, eHeartbeatTimeout
        send this.ref, eClientRequest
        send this.ref, eAdvanceCommit
        send this.ref, eReset
        goto Follower
      }
      defer eRequestVote, eRequestVoteReply, eAppendEntries, eAppendEntriesReply,
        eElectionTimeout, eHeartbeatTimeout, eClientRequest, eAdvanceCommit, eReset,
        eElected, eCommitted
    }

    state Follower {
      on eElectionTimeout {
        send this.ref, eElectionTimeout
        currentTerm = currentTerm + 1
        votedFor = this.ref
        votesGranted = ∅
        send this.ref, eRequestVoteReply, (voter = this.ref, term = currentTerm, granted = true)
        foreach (j in servers)
          invariant requests :
            new_sends e => e is eRequestVote ∧ e.target ∈ servers ∧
              (eRequestVote_payload_of e).candidate = this.ref ∧
              (eRequestVote_payload_of e).term = currentTerm ∧
              (eRequestVote_payload_of e).lastLogIndex = len - 1 ∧
              (eRequestVote_payload_of e).lastLogTerm = lastTermOf log len ;
        {
          if j ≠ this.ref then do
            send j, eRequestVote,
              (candidate = this.ref, term = currentTerm, lastLogIndex = len - 1,
               lastLogTerm = lastTermOf log len)
        }
        goto Candidate
      }

      on eRequestVote (q : tRequestVote) {
        votedFor = if q.term > currentTerm then PLean.MachineRef.null else votedFor
        currentTerm = if q.term > currentTerm then q.term else currentTerm
        if q.term = currentTerm ∧
            (votedFor = PLean.MachineRef.null ∨ votedFor = q.candidate) ∧
            (q.lastLogTerm > lastTermOf log len ∨
              (q.lastLogTerm = lastTermOf log len ∧ q.lastLogIndex ≥ len - 1)) then do
          votedFor = q.candidate
          send q.candidate, eRequestVoteReply, (voter = this.ref, term = currentTerm, granted = true)
        else do
          send q.candidate, eRequestVoteReply, (voter = this.ref, term = currentTerm, granted = false)
      }

      on eRequestVoteReply (r : tRequestVoteReply) {
        votedFor = if r.term > currentTerm then PLean.MachineRef.null else votedFor
        currentTerm = if r.term > currentTerm then r.term else currentTerm
      }

      on eAppendEntries (m : tAppendEntries) {
        votedFor = if m.term > currentTerm then PLean.MachineRef.null else votedFor
        currentTerm = if m.term > currentTerm then m.term else currentTerm
        if m.term < currentTerm then do
          send m.leader, eAppendEntriesReply,
            (follower = this.ref, term = currentTerm, success = false, matchIndex = -1, alog = log)
        else do
          if m.prevLogIndex = -1 ∨
              (m.prevLogIndex ∈ log ∧ (log[m.prevLogIndex]).term = m.prevLogTerm) then do
            if m.hasEntry = false then do
              commitIndex =
                if m.leaderCommit > commitIndex then min m.leaderCommit m.prevLogIndex
                else commitIndex
              send m.leader, eAppendEntriesReply,
                (follower = this.ref, term = currentTerm, success = true,
                 matchIndex = m.prevLogIndex, alog = log)
            else do
              if m.prevLogIndex + 1 ∈ log ∧ (log[m.prevLogIndex + 1]).term = m.ent.term then do
                commitIndex =
                  if m.leaderCommit > commitIndex then min m.leaderCommit (m.prevLogIndex + 1)
                  else commitIndex
                send m.leader, eAppendEntriesReply,
                  (follower = this.ref, term = currentTerm, success = true,
                   matchIndex = m.prevLogIndex + 1, alog = log)
              else do
                if m.prevLogIndex + 1 ∈ log then do
                  log -= (len - 1)
                  len = len - 1
                else do
                  log[m.prevLogIndex + 1] = m.ent
                  len = len + 1
                  commitIndex =
                    if m.leaderCommit > commitIndex then min m.leaderCommit (m.prevLogIndex + 1)
                    else commitIndex
                  send m.leader, eAppendEntriesReply,
                    (follower = this.ref, term = currentTerm, success = true,
                     matchIndex = m.prevLogIndex + 1, alog = log)
          else do
            send m.leader, eAppendEntriesReply,
              (follower = this.ref, term = currentTerm, success = false, matchIndex = -1,
               alog = log)
      }

      on eAppendEntriesReply (a : tAppendEntriesReply) {
        votedFor = if a.term > currentTerm then PLean.MachineRef.null else votedFor
        currentTerm = if a.term > currentTerm then a.term else currentTerm
      }

      on eReset {
        send this.ref, eReset
        commitIndex = -1
        votesGranted = ∅
        nextIndex = ∅
        matchIndex = ∅
      }

      defer eHeartbeatTimeout, eClientRequest, eAdvanceCommit
      ignore eElected, eCommitted
    }

    state Candidate {
      on eElectionTimeout {
        send this.ref, eElectionTimeout
        currentTerm = currentTerm + 1
        votedFor = this.ref
        votesGranted = ∅
        send this.ref, eRequestVoteReply, (voter = this.ref, term = currentTerm, granted = true)
        foreach (j in servers)
          invariant requests :
            new_sends e => e is eRequestVote ∧ e.target ∈ servers ∧
              (eRequestVote_payload_of e).candidate = this.ref ∧
              (eRequestVote_payload_of e).term = currentTerm ∧
              (eRequestVote_payload_of e).lastLogIndex = len - 1 ∧
              (eRequestVote_payload_of e).lastLogTerm = lastTermOf log len ;
        {
          if j ≠ this.ref then do
            send j, eRequestVote,
              (candidate = this.ref, term = currentTerm, lastLogIndex = len - 1,
               lastLogTerm = lastTermOf log len)
        }
      }

      on eRequestVote (q : tRequestVote) {
        if q.term > currentTerm then do
          currentTerm = q.term
          votedFor = PLean.MachineRef.null
          goto Follower
        else do
          send q.candidate, eRequestVoteReply, (voter = this.ref, term = currentTerm, granted = false)
      }

      on eRequestVoteReply (r : tRequestVoteReply) {
        if r.term > currentTerm then do
          currentTerm = r.term
          votedFor = PLean.MachineRef.null
          goto Follower
        else do
          if r.term = currentTerm ∧ r.granted = true then do
            votesGranted += (r.voter)
            if (votesGranted.card : Int) ≥ (servers.card : Int) / 2 + 1 then do
              nextIndex = ∅
              matchIndex = ∅
              send this.ref, eElected,
                (leader = this.ref, term = currentTerm, voters = votesGranted, elog = log)
              goto Leader
      }

      on eAppendEntries (m : tAppendEntries) {
        if m.term ≥ currentTerm then do
          votedFor = if m.term > currentTerm then PLean.MachineRef.null else votedFor
          currentTerm = m.term
          goto Follower
        else do
          send m.leader, eAppendEntriesReply,
            (follower = this.ref, term = currentTerm, success = false, matchIndex = -1, alog = log)
      }

      on eAppendEntriesReply (a : tAppendEntriesReply) {
        if a.term > currentTerm then do
          currentTerm = a.term
          votedFor = PLean.MachineRef.null
          goto Follower
      }

      on eReset {
        send this.ref, eReset
        commitIndex = -1
        votesGranted = ∅
        nextIndex = ∅
        matchIndex = ∅
        goto Follower
      }

      defer eHeartbeatTimeout, eClientRequest, eAdvanceCommit
      ignore eElected, eCommitted
    }

    state Leader {
      on eHeartbeatTimeout {
        send this.ref, eHeartbeatTimeout
        let j ← choose servers
        var ni : Int
        ni = len
        if j ∈ nextIndex then do
          ni = nextIndex[j]
        ni = max 0 (min ni len)
        var prevTerm : Int
        prevTerm = 0
        if ni > 0 then do
          prevTerm = (log[ni - 1]).term
        if ni < len then do
          send j, eAppendEntries,
            (leader = this.ref, term = currentTerm, prevLogIndex = ni - 1,
             prevLogTerm = prevTerm, hasEntry = true, ent = log[ni],
             leaderCommit = commitIndex)
        else do
          send j, eAppendEntries,
            (leader = this.ref, term = currentTerm, prevLogIndex = ni - 1,
             prevLogTerm = prevTerm, hasEntry = false, ent = { term := 0, val := 0 },
             leaderCommit = commitIndex)
      }

      on eClientRequest {
        send this.ref, eClientRequest
        let v ← choose (100 : Int)
        log[len] = { term := currentTerm, val := v }
        len = len + 1
        send this.ref, eAppendEntriesReply,
          (follower = this.ref, term = currentTerm, success = true, matchIndex = len - 1,
           alog = log)
      }

      on eAdvanceCommit {
        send this.ref, eAdvanceCommit
        if len > 0 then do
          let k ← choose (len - 1)
          if ((agreeSet matchIndex k).card : Int) ≥ (servers.card : Int) / 2 + 1 ∧
              k > commitIndex ∧ (log[k]).term = currentTerm then do
            commitIndex = k
            send this.ref, eCommitted,
              (leader = this.ref, term = currentTerm, index = k, ent = log[k],
               agree = agreeSet matchIndex k)
      }

      on eRequestVote (q : tRequestVote) {
        if q.term > currentTerm then do
          currentTerm = q.term
          votedFor = PLean.MachineRef.null
          goto Follower
        else do
          send q.candidate, eRequestVoteReply, (voter = this.ref, term = currentTerm, granted = false)
      }

      on eRequestVoteReply (r : tRequestVoteReply) {
        if r.term > currentTerm then do
          currentTerm = r.term
          votedFor = PLean.MachineRef.null
          goto Follower
      }

      on eAppendEntries (m : tAppendEntries) {
        if m.term > currentTerm then do
          currentTerm = m.term
          votedFor = PLean.MachineRef.null
          goto Follower
        else do
          send m.leader, eAppendEntriesReply,
            (follower = this.ref, term = currentTerm, success = false, matchIndex = -1, alog = log)
      }

      on eAppendEntriesReply (a : tAppendEntriesReply) {
        if a.term > currentTerm then do
          currentTerm = a.term
          votedFor = PLean.MachineRef.null
          goto Follower
        else do
          if a.term = currentTerm then do
            if a.success = true then do
              matchIndex[a.follower] = a.matchIndex
              nextIndex[a.follower] = a.matchIndex + 1
            else do
              var ni : Int
              ni = len
              if a.follower ∈ nextIndex then do
                ni = nextIndex[a.follower]
              nextIndex[a.follower] = max 0 (ni - 1)
      }

      on eReset {
        send this.ref, eReset
        commitIndex = -1
        votesGranted = ∅
        nextIndex = ∅
        matchIndex = ∅
        goto Follower
      }

      defer eElectionTimeout
      ignore eElected, eCommitted
    }
  }

  init-holds ∀ r : PLean.MachineRef, r ∈ servers → is_Server r s
  init-holds ∀ n : Server, n.ref ∈ servers
  init-holds (0 : Nat) < servers.card
  init-holds ∀ n : Server, n.currentTerm = 0 ∧ n.votedFor = PLean.MachineRef.null ∧
    n.len = 0 ∧ n.commitIndex = -1
  init-holds ∀ (n : Server) (i : Int), ¬ (i ∈ n.log)
  init-holds ∀ (n : Server) (v : PLean.MachineRef), ¬ (v ∈ n.votesGranted)
  init-holds ∀ (n : Server) (v : PLean.MachineRef), ¬ (v ∈ n.nextIndex) ∧ ¬ (v ∈ n.matchIndex)

  -- The cluster, and where each kind of message goes.
  Lemma config {
    invariant servers_are : ∀ r : PLean.MachineRef, r ∈ servers → is_Server r s
    invariant servers_all : ∀ n : Server, n.ref ∈ servers
    invariant servers_nonempty : (0 : Nat) < servers.card
    invariant rv_routing :
      ∀ q : eRequestVote, sent q s → q.target ∈ servers ∧ is_Server q.candidate s
    invariant rvr_routing :
      ∀ r : eRequestVoteReply, sent r s → is_Server r.target s ∧ r.voter ∈ servers
    invariant ae_routing : ∀ m : eAppendEntries, sent m s → is_Server m.leader s
    invariant aer_routing :
      ∀ a : eAppendEntriesReply, sent a s → is_Server a.target s ∧ is_Server a.follower s
    invariant elected_routing : ∀ E : eElected, sent E s → is_Server E.leader s
  }

  -- A log's entries are at `0 … len - 1`.
  Lemma logs {
    invariant log_len : ∀ n : Server, 0 ≤ n.len
    invariant log_keys : ∀ (n : Server) (i : Int), i ∈ n.log → 0 ≤ i ∧ i < n.len
    invariant log_full : ∀ (n : Server) (i : Int), 0 ≤ i → i < n.len → i ∈ n.log
  }

  -- A server grants at most one vote per term, to the server it records in `votedFor`.
  Lemma votes {
    invariant vote_term :
      ∀ (r : eRequestVoteReply) (n : Server), sent r s → r.voter = n.ref →
        r.term ≤ n.currentTerm
    invariant vote_recorded :
      ∀ (r : eRequestVoteReply) (n : Server), sent r s → r.granted = true → r.voter = n.ref →
        r.term = n.currentTerm → n.votedFor = r.target
    invariant vote_unique :
      ∀ r1 r2 : eRequestVoteReply, sent r1 s → sent r2 s → r1.granted = true →
        r2.granted = true → r1.voter = r2.voter → r1.term = r2.term → r1.target = r2.target
  }

  -- The votes a Candidate (or the Leader it became) has counted in its term.
  Lemma tally {
    invariant votes_in_servers :
      ∀ (c : Server) (v : PLean.MachineRef), v ∈ c.votesGranted → v ∈ servers
    invariant votes_term :
      ∀ c v : Server,
        (stateOf c.ref s = some Server.Candidate_st ∨ stateOf c.ref s = some Server.Leader_st) →
        v.ref ∈ c.votesGranted → c.currentTerm ≤ v.currentTerm
    invariant votes_voted :
      ∀ c v : Server,
        (stateOf c.ref s = some Server.Candidate_st ∨ stateOf c.ref s = some Server.Leader_st) →
        v.ref ∈ c.votesGranted → v.currentTerm = c.currentTerm → v.votedFor = c.ref
    invariant votes_owner :
      ∀ (r : eRequestVoteReply) (c : Server), sent r s → r.granted = true →
        (stateOf c.ref s = some Server.Candidate_st ∨ stateOf c.ref s = some Server.Leader_st) →
        r.term = c.currentTerm → r.voter ∈ c.votesGranted → r.target = c.ref
    invariant votes_disjoint :
      ∀ (c1 c2 : Server) (v : PLean.MachineRef),
        (stateOf c1.ref s = some Server.Candidate_st ∨ stateOf c1.ref s = some Server.Leader_st) →
        (stateOf c2.ref s = some Server.Candidate_st ∨ stateOf c2.ref s = some Server.Leader_st) →
        c1.currentTerm = c2.currentTerm → v ∈ c1.votesGranted → v ∈ c2.votesGranted → c1 = c2
    invariant leader_quorum :
      ∀ c : Server, stateOf c.ref s = some Server.Leader_st →
        ((c.votesGranted).card : Int) ≥ (servers.card : Int) / 2 + 1
  }

  -- Two majorities of the cluster share a member. This says nothing about the state; its base
  -- case is proved by hand. The first majority is one a handler has just completed.
  Lemma quorum {
    invariant quorum_intersection :
      ∀ (q1 q2 : set[PLean.MachineRef]) (x : PLean.MachineRef),
        (∀ a, a ∈ q1 → a ∈ servers) → x ∈ servers → (∀ a, a ∈ q2 → a ∈ servers) →
        ((q1.add x).card : Int) ≥ (servers.card : Int) / 2 + 1 →
        (q2.card : Int) ≥ (servers.card : Int) / 2 + 1 →
        x ∈ q2 ∨ ∃ a, a ∈ q1 ∧ a ∈ q2
  }

  -- Every election that was won (`eElected`, a ghost record): its quorum, and its leader.
  Lemma records {
    invariant elected_quorum :
      ∀ E : eElected, sent E s → ((E.voters).card : Int) ≥ (servers.card : Int) / 2 + 1
    invariant elected_voters :
      ∀ (E : eElected) (v : PLean.MachineRef), sent E s → v ∈ E.voters → v ∈ servers
    invariant elected_voter_term :
      ∀ (E : eElected) (v : Server), sent E s → v.ref ∈ E.voters → E.term ≤ v.currentTerm
    invariant elected_voted :
      ∀ (E : eElected) (v : Server), sent E s → v.ref ∈ E.voters →
        v.currentTerm = E.term → v.votedFor = E.leader
    invariant elected_owner :
      ∀ (r : eRequestVoteReply) (E : eElected), sent r s → sent E s → r.granted = true →
        r.term = E.term → r.voter ∈ E.voters → r.target = E.leader
    invariant elected_disjoint :
      ∀ (E : eElected) (c : Server) (v : PLean.MachineRef), sent E s →
        (stateOf c.ref s = some Server.Candidate_st ∨ stateOf c.ref s = some Server.Leader_st) →
        c.currentTerm = E.term → v ∈ E.voters → v ∈ c.votesGranted → c.ref = E.leader
    invariant elected_leader_term :
      ∀ (E : eElected) (n : Server), sent E s → E.leader = n.ref → E.term ≤ n.currentTerm
    invariant elected_not_candidate :
      ∀ (E : eElected) (n : Server), sent E s → E.leader = n.ref → E.term = n.currentTerm →
        stateOf n.ref s ≠ some Server.Candidate_st
    invariant elected_unique :
      ∀ E1 E2 : eElected, sent E1 s → sent E2 s → E1.term = E2.term → E1 = E2
    invariant leader_elected :
      ∀ n : Server, stateOf n.ref s = some Server.Leader_st →
        ∃ E : eElected, sent E s ∧ E.term = n.currentTerm ∧ E.leader = n.ref
  }

  -- Raft's Election Safety: at most one leader per term.
  Theorem election_safety {
    invariant unique_leader :
      ∀ c1 c2 : Server,
        stateOf c1.ref s = some Server.Leader_st → stateOf c2.ref s = some Server.Leader_st →
        c1.currentTerm = c2.currentTerm → c1 = c2
  }

  -- The definitions of `lastTermOf` and `agreeSet`. This says nothing about the state; the base cases are
  -- proved by hand.
  Lemma defs {
    invariant last_term_some :
      ∀ (lg : map[Int, tEntry]) (n : Int) (y : tEntry), lg[n - 1]? = some y → lastTermOf lg n = y.term
    invariant last_term_none :
      ∀ (lg : map[Int, tEntry]) (n : Int), lg[n - 1]? = none → lastTermOf lg n = 0
    invariant agree_mem :
      ∀ (mi : map[PLean.MachineRef, Int]) (k : Int) (x : PLean.MachineRef), x ∈ agreeSet mi k →
        x ∈ servers ∧ x ∈ mi ∧ ∀ v : Int, mi[x]? = some v → k ≤ v
  }

  -- Candidates and Leaders are past the initial term 0.
  Lemma roles {
    invariant term_nonneg : ∀ n : Server, 0 ≤ n.currentTerm
    invariant role_term :
      ∀ n : Server,
        (stateOf n.ref s = some Server.Candidate_st ∨ stateOf n.ref s = some Server.Leader_st) →
        1 ≤ n.currentTerm
  }

  -- The terms of entries.
  Lemma log_terms {
    invariant log_term_pos :
      ∀ (n : Server) (i : Int) (e : tEntry), n.log[i]? = some e → 1 ≤ e.term
    invariant log_term_bound :
      ∀ (n : Server) (i : Int) (e : tEntry), n.log[i]? = some e → e.term ≤ n.currentTerm
    invariant ae_shape :
      ∀ m : eAppendEntries, sent m s → -1 ≤ m.prevLogIndex ∧
        (m.prevLogIndex = -1 → m.prevLogTerm = 0) ∧
        (m.hasEntry = true → 1 ≤ (m.ent).term ∧ (m.ent).term ≤ m.term)
  }

  -- Raft's Log Matching, with what an `eAppendEntries` says about every log: an entry it
  -- carries is the one at its index in every log that has an entry of that term there,
  -- and that log has `prevLogTerm` just before.
  Theorem log_matching {
    invariant logs_match :
      ∀ (n1 n2 : Server) (i j : Int) (e1 e2 : tEntry), n1.log[i]? = some e1 →
        n2.log[i]? = some e2 → e1.term = e2.term → 0 ≤ j → j ≤ i → n1.log[j]? = n2.log[j]?
    invariant ae_matching :
      ∀ (m : eAppendEntries) (n : Server) (e : tEntry), sent m s → m.hasEntry = true →
        n.log[m.prevLogIndex + 1]? = some e → e.term = (m.ent).term → e = m.ent
    invariant ae_matching_prev :
      ∀ (m : eAppendEntries) (n : Server) (e p : tEntry), sent m s → m.hasEntry = true →
        n.log[m.prevLogIndex + 1]? = some e → e.term = (m.ent).term →
        n.log[m.prevLogIndex]? = some p → p.term = m.prevLogTerm
    invariant ae_pair :
      ∀ m1 m2 : eAppendEntries, sent m1 s → sent m2 s → m1.hasEntry = true →
        m2.hasEntry = true → m1.prevLogIndex = m2.prevLogIndex → (m1.ent).term = (m2.ent).term →
        m1.ent = m2.ent ∧ m1.prevLogTerm = m2.prevLogTerm
  }

  -- Entries of a Leader's term are copies of its own: none existed when it was elected.
  Lemma owns {
    invariant leader_owns :
      ∀ (l n : Server) (i : Int) (e : tEntry), stateOf l.ref s = some Server.Leader_st →
        n.log[i]? = some e → e.term = l.currentTerm → l.log[i]? = some e
    invariant ae_leader_owns :
      ∀ (m : eAppendEntries) (l : Server), sent m s → stateOf l.ref s = some Server.Leader_st →
        m.hasEntry = true → (m.ent).term = l.currentTerm → l.log[m.prevLogIndex + 1]? = some m.ent
    invariant entry_elected :
      ∀ (n : Server) (i : Int) (e : tEntry), n.log[i]? = some e →
        ∃ E : eElected, sent E s ∧ E.term = e.term
    invariant ae_elected :
      ∀ m : eAppendEntries, sent m s → m.hasEntry = true →
        ∃ E : eElected, sent E s ∧ E.term = (m.ent).term
    invariant elog_owns :
      ∀ (E : eElected) (l : Server) (i : Int) (x : tEntry), sent E s →
        stateOf l.ref s = some Server.Leader_st → E.elog[i]? = some x → x.term = l.currentTerm →
        l.log[i]? = some x
    invariant elog_entry_elected :
      ∀ (D : eElected) (i : Int) (x : tEntry), sent D s → D.elog[i]? = some x →
        ∃ F : eElected, sent F s ∧ F.term = x.term
  }

  -- What a Candidate's log and an election's log (`elog`, the leader's log when it won) hold.
  Lemma elogs {
    invariant cand_log_lower :
      ∀ (c : Server) (j : Int) (x : tEntry), stateOf c.ref s = some Server.Candidate_st →
        c.log[j]? = some x → x.term < c.currentTerm
    invariant elog_lower :
      ∀ (E : eElected) (j : Int) (x : tEntry), sent E s → E.elog[j]? = some x → x.term < E.term
    invariant elog_nonneg : ∀ (E : eElected) (i : Int), sent E s → i ∈ E.elog → 0 ≤ i
    invariant elog_keys :
      ∀ (E : eElected) (i k : Int), sent E s → i ∈ E.elog → 0 ≤ k → k ≤ i → k ∈ E.elog
    invariant ae_mono :
      ∀ m : eAppendEntries, sent m s → m.hasEntry = true → 0 ≤ m.prevLogIndex →
        m.prevLogTerm ≤ (m.ent).term
    invariant log_mono :
      ∀ (n : Server) (i j : Int) (x y : tEntry), n.log[i]? = some x → n.log[j]? = some y →
        i ≤ j → x.term ≤ y.term
    invariant vote_target_term :
      ∀ (r : eRequestVoteReply) (n : Server), sent r s → r.granted = true → r.target = n.ref →
        r.term ≤ n.currentTerm
    invariant rv_term :
      ∀ (q : eRequestVote) (n : Server), sent q s → q.candidate = n.ref → q.term ≤ n.currentTerm
    invariant rv_cand_log :
      ∀ (q : eRequestVote) (c : Server), sent q s → q.candidate = c.ref →
        q.term = c.currentTerm → stateOf c.ref s = some Server.Candidate_st →
        q.lastLogIndex = c.len - 1 ∧ q.lastLogTerm = lastTermOf c.log c.len
  }

  -- Entries of a term extend the log its leader was elected with (`ext`), and fill the
  -- indices after it (`tblock`). An `eAppendEntries` agrees with the elections' logs.
  Lemma extension {
    invariant ext :
      ∀ (E : eElected) (n : Server) (i j : Int) (x y : tEntry), sent E s → n.log[j]? = some x →
        x.term = E.term → E.elog[i]? = some y → n.log[i]? = some y
    invariant tblock :
      ∀ (E : eElected) (n : Server) (i j : Int) (x y : tEntry), sent E s → n.log[j]? = some x →
        x.term = E.term → 0 ≤ i → i ≤ j → ¬ (i ∈ E.elog) → n.log[i]? = some y → y.term = E.term
    invariant elog_match :
      ∀ (E : eElected) (n : Server) (i j : Int) (x y : tEntry), sent E s → E.elog[i]? = some x →
        n.log[i]? = some y → x.term = y.term → 0 ≤ j → j ≤ i → E.elog[j]? = n.log[j]?
    invariant leader_extends :
      ∀ (E : eElected) (n : Server) (j : Int) (x : tEntry), sent E s →
        stateOf n.ref s = some Server.Leader_st → E.leader = n.ref → E.term = n.currentTerm →
        E.elog[j]? = some x → n.log[j]? = some x
    invariant leader_tail :
      ∀ (E : eElected) (n : Server) (j : Int) (x : tEntry), sent E s →
        stateOf n.ref s = some Server.Leader_st → E.leader = n.ref → E.term = n.currentTerm →
        n.log[j]? = some x → ¬ (j ∈ E.elog) → x.term = n.currentTerm
    invariant ae_record :
      ∀ m : eAppendEntries, sent m s → ∃ E : eElected, sent E s ∧ E.term = m.term
    invariant ae_elog :
      ∀ (m : eAppendEntries) (E : eElected) (x : tEntry), sent m s → sent E s →
        m.hasEntry = true → E.term = m.term → E.elog[m.prevLogIndex + 1]? = some x → x = m.ent
    invariant ae_elog_tail :
      ∀ (m : eAppendEntries) (E : eElected), sent m s → sent E s → m.hasEntry = true →
        E.term = m.term → ¬ (m.prevLogIndex + 1 ∈ E.elog) → (m.ent).term = m.term
    invariant ae_ext :
      ∀ (m : eAppendEntries) (E : eElected) (i : Int), sent m s → sent E s →
        m.hasEntry = true → E.term = (m.ent).term → i ∈ E.elog → i ≤ m.prevLogIndex
    invariant ae_ext_prev :
      ∀ (m : eAppendEntries) (E : eElected) (p : tEntry), sent m s → sent E s →
        m.hasEntry = true → E.term = (m.ent).term → E.elog[m.prevLogIndex]? = some p →
        p.term = m.prevLogTerm
    invariant ae_ext_tail :
      ∀ (m : eAppendEntries) (E : eElected), sent m s → sent E s → m.hasEntry = true →
        E.term = (m.ent).term → 0 ≤ m.prevLogIndex → ¬ (m.prevLogIndex ∈ E.elog) →
        m.prevLogTerm = (m.ent).term
    invariant ae_matching_elog :
      ∀ (m : eAppendEntries) (E : eElected) (e : tEntry), sent m s → sent E s →
        m.hasEntry = true → E.elog[m.prevLogIndex + 1]? = some e → e.term = (m.ent).term → e = m.ent
    invariant ae_matching_elog_prev :
      ∀ (m : eAppendEntries) (E : eElected) (e p : tEntry), sent m s → sent E s →
        m.hasEntry = true → E.elog[m.prevLogIndex + 1]? = some e → e.term = (m.ent).term →
        E.elog[m.prevLogIndex]? = some p → p.term = m.prevLogTerm
  }

  -- An acknowledgement (`eAppendEntriesReply` with `success`): its ghost `alog`, the
  -- follower's log when it acknowledged, agrees with the leader's up to `matchIndex`.
  Lemma acks {
    -- An `eAppendEntries` (or an acknowledgement) of a server's current term is not to or
    -- from a Candidate.
    invariant ae_sender :
      ∀ (m : eAppendEntries) (n : Server), sent m s → m.leader = n.ref →
        m.term ≤ n.currentTerm ∧
        (m.term = n.currentTerm → stateOf n.ref s ≠ some Server.Candidate_st)
    invariant ack_target :
      ∀ (a : eAppendEntriesReply) (n : Server), sent a s → a.success = true → a.target = n.ref →
        a.term ≤ n.currentTerm ∧
        (a.term = n.currentTerm → stateOf n.ref s ≠ some Server.Candidate_st)
    invariant ack_term :
      ∀ (a : eAppendEntriesReply) (n : Server), sent a s → a.follower = n.ref →
        a.term ≤ n.currentTerm
    invariant ae_from_leader :
      ∀ (m : eAppendEntries) (l : Server) (p : tEntry), sent m s →
        stateOf l.ref s = some Server.Leader_st → m.leader = l.ref → m.term = l.currentTerm →
        (0 ≤ m.prevLogIndex → m.prevLogIndex ∈ l.log) ∧
        (l.log[m.prevLogIndex]? = some p → p.term = m.prevLogTerm) ∧
        (m.hasEntry = true → l.log[m.prevLogIndex + 1]? = some m.ent)
    invariant ack_correct :
      ∀ (a : eAppendEntriesReply) (l : Server) (j : Int) (x : tEntry), sent a s →
        a.success = true → a.target = l.ref → stateOf l.ref s = some Server.Leader_st →
        a.term = l.currentTerm → 0 ≤ j → j ≤ a.matchIndex → a.alog[j]? = some x →
        l.log[j]? = some x
    invariant ack_keys :
      ∀ (a : eAppendEntriesReply) (j : Int), sent a s → a.success = true → 0 ≤ j →
        j ≤ a.matchIndex → j ∈ a.alog
    invariant match_acked :
      ∀ (l : Server) (j : PLean.MachineRef) (mi : Int), stateOf l.ref s = some Server.Leader_st →
        l.matchIndex[j]? = some mi →
        ∃ a : eAppendEntriesReply, sent a s ∧ a.success = true ∧ a.follower = j ∧
          a.target = l.ref ∧ a.term = l.currentTerm ∧ a.matchIndex = mi
  }

  -- An entry acknowledged in a term stays in the follower's log, and is in the log of every
  -- Candidate it votes for and every leader it elects, unless an election in between was
  -- won without it.
  Lemma carries {
    invariant ack_survives :
      ∀ (a : eAppendEntriesReply) (u : Server) (j : Int) (x : tEntry), sent a s →
        a.success = true → a.follower = u.ref → 0 ≤ j → j ≤ a.matchIndex →
        a.alog[j]? = some x → x.term = a.term → u.log[j]? ≠ some x →
        ∃ E : eElected, sent E s ∧ a.term < E.term ∧ E.term ≤ u.currentTerm ∧ E.elog[j]? ≠ some x
    invariant vote_carries :
      ∀ (a : eAppendEntriesReply) (r : eRequestVoteReply) (c : Server) (j : Int) (x : tEntry),
        sent a s → sent r s → a.success = true → r.granted = true → r.voter = a.follower →
        a.term < r.term → r.target = c.ref → r.term = c.currentTerm →
        stateOf c.ref s = some Server.Candidate_st → 0 ≤ j → j ≤ a.matchIndex →
        a.alog[j]? = some x → x.term = a.term → c.log[j]? ≠ some x →
        ∃ E : eElected, sent E s ∧ a.term < E.term ∧ E.term ≤ r.term ∧ E.elog[j]? ≠ some x
    invariant elect_carries :
      ∀ (a : eAppendEntriesReply) (F : eElected) (j : Int) (x : tEntry), sent a s → sent F s →
        a.success = true → a.follower ∈ F.voters → a.term < F.term → 0 ≤ j →
        j ≤ a.matchIndex → a.alog[j]? = some x → x.term = a.term → F.elog[j]? ≠ some x →
        ∃ E : eElected, sent E s ∧ a.term < E.term ∧ E.term < F.term ∧ E.elog[j]? ≠ some x
    invariant votes_from_reply :
      ∀ (c : Server) (u : PLean.MachineRef),
        (stateOf c.ref s = some Server.Candidate_st ∨ stateOf c.ref s = some Server.Leader_st) →
        u ∈ c.votesGranted →
        ∃ r : eRequestVoteReply, sent r s ∧ r.granted = true ∧ r.voter = u ∧ r.target = c.ref ∧
          r.term = c.currentTerm
  }

  -- Every commit (`eCommitted`, a ghost record): the quorum that acknowledged it, and that
  -- every election of a later term was won with it.
  Lemma commits {
    invariant commit_quorum :
      ∀ (C : eCommitted) (u : PLean.MachineRef), sent C s → u ∈ C.agree →
        ∃ a : eAppendEntriesReply, sent a s ∧ a.success = true ∧ a.follower = u ∧
          a.term = C.term ∧ C.index ≤ a.matchIndex ∧ a.alog[C.index]? = some C.ent
    invariant commit_agree :
      ∀ (C : eCommitted) (u : PLean.MachineRef), sent C s → u ∈ C.agree → u ∈ servers
    invariant commit_card :
      ∀ C : eCommitted, sent C s → ((C.agree).card : Int) ≥ (servers.card : Int) / 2 + 1
    invariant commit_term : ∀ C : eCommitted, sent C s → (C.ent).term = C.term ∧ 0 ≤ C.index
    invariant commit_record :
      ∀ C : eCommitted, sent C s → ∃ E : eElected, sent E s ∧ E.term = C.term
    invariant commit_leader :
      ∀ (C : eCommitted) (n : Server), sent C s → stateOf n.ref s = some Server.Leader_st →
        n.currentTerm = C.term → n.log[C.index]? = some C.ent
    invariant commit_not_in_elog :
      ∀ (C : eCommitted) (E : eElected), sent C s → sent E s → E.term = C.term →
        ¬ (C.index ∈ E.elog)
    invariant committed_in_elections :
      ∀ (C : eCommitted) (E : eElected), sent C s → sent E s → C.term < E.term →
        E.elog[C.index]? = some C.ent
  }

  -- Raft's Leader Completeness: an entry committed in a term is in the log of the leader of
  -- every later term, at the same index (and, by Log Matching, so is everything before it).
  Theorem leader_completeness {
    invariant leader_complete :
      ∀ (C : eCommitted) (n : Server), sent C s → stateOf n.ref s = some Server.Leader_st →
        C.term ≤ n.currentTerm → n.log[C.index]? = some C.ent
  }

  -- Raft's State Machine Safety, for the entries leaders commit: no two different entries are
  -- committed at the same index.
  Theorem state_machine_safety {
    invariant committed_unique :
      ∀ C1 C2 : eCommitted, sent C1 s → sent C2 s → C1.index = C2.index → C1.ent = C2.ent
  }

  Proof {
    prove config ;
    prove logs ;
    prove votes using config ;
    prove tally using config, votes ;
    prove quorum ;
    prove records using config, votes, tally, quorum ;
    prove election_safety using config, tally, quorum, records ;
    prove defs ;
    prove roles ;
    prove log_terms using logs, roles ;
    prove log_matching using logs, log_terms, owns ;
    prove owns using config, logs, log_matching, election_safety, records, tally, quorum ;
    prove elogs using logs, log_terms, roles, defs ;
    prove acks using logs, log_matching ;
    prove extension using logs, log_terms, log_matching, elogs, owns, records, election_safety,
      config, tally, quorum ;
    prove carries using logs, log_terms, log_matching, elogs, extension, acks, votes, tally,
      records, config, quorum, defs, owns ;
    prove commits using logs, acks, carries, records, election_safety, quorum, extension, config,
      tally, defs, elogs ;
    prove leader_completeness using commits, extension, records, election_safety, config, tally,
      quorum, carries, acks, defs, logs ;
    prove state_machine_safety using leader_completeness, commits, elogs, acks, carries, records,
      election_safety, defs ;
  }

end Raft

#gen_module Raft
#pwf        Raft

namespace Raft
open PLean Std.WP

@[pverifyProof] theorem base_quorum :
    ∀ (g : GW), InitConditions g → PostInv "quorum_intersection" (quorum_intersection g) := by
  intro g _
  show quorum_intersection g
  intro q1 q2 x h1 hx h2 hc1 hc2
  have mem_add : ∀ y, (q1.add x).mem y = true → y = x ∨ q1.mem y = true := by
    intro y h
    rw [PSet.mem_add, Bool.or_eq_true, decide_eq_true_eq] at h
    exact h
  have sub : ∀ y, (q1.add x).mem y = true → servers.mem y = true := by
    intro y hy
    rcases mem_add y hy with rfl | h
    · exact hx
    · exact h1 y h
  obtain ⟨y, hy1, hy2⟩ := PSet.quorum_intersect sub h2 (by omega)
  rcases mem_add y hy1 with rfl | h
  · exact Or.inl hy2
  · exact Or.inr ⟨y, h, hy2⟩

theorem mem_of_get {K V : Type} [DecidableEq K] {m : PMap K V} {k : K} {v : V}
    (h : m[k]? = some v) : k ∈ m := by
  rw [PMap.mem_iff, ← PMap.getElem?_eq, h]; rfl

theorem get_of_mem {K V : Type} [DecidableEq K] {m : PMap K V} {k : K} (h : k ∈ m) :
    ∃ v, m[k]? = some v := by
  rw [PMap.mem_iff] at h; rw [PMap.getElem?_eq]; exact Option.isSome_iff_exists.mp h

theorem lastTermOf_some {lg : PMap Int tEntry} {n : Int} {y : tEntry} (h : lg[n - 1]? = some y) :
    lastTermOf lg n = y.term := by
  unfold lastTermOf; rw [h]

theorem lastTermOf_none {lg : PMap Int tEntry} {n : Int} (h : lg[n - 1]? = none) :
    lastTermOf lg n = 0 := by
  unfold lastTermOf; rw [h]

theorem agreeSet_mem (mi : PMap MachineRef Int) (k : Int) (x : MachineRef)
    (h : x ∈ agreeSet mi k) : x ∈ servers ∧ x ∈ mi ∧ ∀ v, mi[x]? = some v → k ≤ v := by
  have hfold : ∀ l : List MachineRef,
      (l.foldr (fun y q => PSet.add q y) PSet.empty).mem x = true → x ∈ l := by
    intro l
    induction l with
    | nil => intro h; simp at h
    | cons y l ih =>
      intro h
      simp only [List.foldr, PSet.mem_add, Bool.or_eq_true, decide_eq_true_eq] at h
      rcases h with rfl | h
      · exact List.mem_cons_self
      · exact List.mem_cons_of_mem _ (ih h)
  have hx := hfold _ h
  rw [List.mem_filter] at hx
  obtain ⟨hs, hp⟩ := hx
  cases hv : mi[x]? with
  | none => rw [hv] at hp; cases hp
  | some v =>
    rw [hv] at hp
    refine ⟨(PSet.mem_support _ _).mp hs, mem_of_get hv, fun w hw => ?_⟩
    cases hw
    exact of_decide_eq_true hp

@[pverifyProof] theorem base_defs :
    ∀ (g : GW), InitConditions g →
      PostInv "last_term_some" (last_term_some g) ∧ PostInv "last_term_none" (last_term_none g) ∧
      PostInv "agree_mem" (agree_mem g) := by
  intro g _
  refine ⟨?_, ?_, ?_⟩
  · show last_term_some g
    intro lg n y h
    exact lastTermOf_some h
  · show last_term_none g
    intro lg n h
    exact lastTermOf_none h
  · show agree_mem g
    intro mi k x h
    exact agreeSet_mem mi k x h

end Raft

namespace Raft
open PLean

/-! ## Goals the solvers prove but crush cannot replay

An invariant that concludes that a message was sent (`∃ e : eV, sent e s ∧ …`) becomes an
existential over the message's index, ends and payload, and crush's reconstruction searches
witnesses one existential at a time. `witness_close` gives the witness: the message the
invariant names before the step (the log is only extended), or a message the step sent (index
`g.clock`, or `g.clock + 1` for the second of two). It first splits the conditionals of the
hypotheses and of the goal (the branches of the step, and whether a machine is the one that
stepped). A goal of a branch that cannot happen (a message the step sent, taken for another, or
two states of one machine) is left to `simp_all` or `grind`, each with a bounded budget. -/

theorem if_pos' {α : Type} {p : Prop} [Decidable p] (h : p) {a b : α} :
    (if p then a else b) = a := by simp [h]

theorem if_neg' {α : Type} {p : Prop} [Decidable p] (h : ¬ p) {a b : α} :
    (if p then a else b) = b := by simp [h]

/-- A message of the log before the step is in the log after it. -/
theorem log_keep {g : GW} {get : Nat → Option (Packet E)} {size id : Nat} {m : Packet E}
    (hlogs : ∀ (j : Nat), g.clock ≤ j → g.log j = none) (h : g.log id = some m) :
    (if g.clock ≤ id ∧ id < size then get id else g.log id) = some m := by
  have hn : ¬ (g.clock ≤ id ∧ id < size) := fun ⟨hge, _⟩ => by
    rw [hlogs id hge] at h
    cases h
  rw [if_neg' hn]
  exact h

/-- The message an invariant names before the step is still there after it. -/
theorem ex_keep {α : Type} {g : GW} {get : Nat → Option (Packet E)} {size : Nat}
    (hlogs : ∀ (j : Nat), g.clock ≤ j → g.log j = none) (mk : α → E) (Q : α → Prop)
    (h : ∃ id src target b, g.log id = some { src := src, dst := target, ev := mk b } ∧ Q b) :
    ∃ id src target b, (if g.clock ≤ id ∧ id < size then get id else g.log id) =
      some { src := src, dst := target, ev := mk b } ∧ Q b := by
  obtain ⟨id, src, target, b, hl, hq⟩ := h
  exact ⟨id, src, target, b, log_keep hlogs hl, hq⟩

/-- The second message of a step that sends two. -/
theorem log_second {lg : Nat → Option (Packet E)} {c : Nat} {m : Packet E} {x : Option (Packet E)} :
    (if c ≤ c + 1 ∧ c + 1 < c + 1 + 1 then (if c + 1 = c + 1 then some m else x) else lg (c + 1)) =
      some m := by
  rw [if_pos' ⟨Nat.le_succ c, Nat.lt_succ_self (c + 1)⟩, if_pos' rfl]

/-- The message of a step that sends one. -/
theorem log_one {lg : Nat → Option (Packet E)} {c : Nat} {m : Packet E} :
    (if c ≤ c ∧ c < c + 1 then (if c = c then some m else none) else lg c) = some m := by
  rw [if_pos' ⟨Nat.le_refl c, Nat.lt_succ_self c⟩, if_pos' rfl]

open Lean Elab Tactic Meta

/-- Split each `if` of the proposition hypotheses, and each disjunction among them, until none
is left (`fuel` bounds the splits along a branch). -/
partial def splitHyps (g : MVarId) (fuel : Nat) : MetaM (List MVarId) := g.withContext do
  if fuel == 0 then return [g]
  for d in ← getLCtx do
    if d.isImplementationDetail then continue
    unless ← isProp d.type do continue
    if let some (g₁, g₂) ← splitIfLocalDecl? g d.fvarId then
      return (← splitHyps g₁ (fuel - 1)) ++ (← splitHyps g₂ (fuel - 1))
    if (← whnfR d.type).isAppOfArity ``Or 2 then
      let gs ← g.cases d.fvarId
      let mut out := []
      for s in gs do out := out ++ (← splitHyps s.mvarId (fuel - 1))
      return out
  return [g]

elab "split_hyps" : tactic => liftMetaTactic fun g => splitHyps g 12

/-- The conjuncts left once the witness is chosen. -/
macro "witness_rest" : tactic => `(tactic| (
  repeat' (first | rfl | assumption | (intros; assumption) | constructor | (simp; done))))

/-- Split the hypotheses, substitute the equations between variables, and compute set
membership and record fields. -/
macro "witness_split" : tactic => `(tactic| (
  split_hyps
  all_goals (try subst_vars)
  all_goals (try simp only [Option.some.injEq, PSet.mem_add, PSet.mem_empty, Bool.or_eq_true,
    decide_eq_true_eq, Bool.or_false, Bool.false_or, Bool.false_eq_true, or_false, false_or]
    at *)))

/-- Close a goal `∃ id src target b, log id = some ⟨src, target, ev b⟩ ∧ …` left by
`pverify_auto`. -/
macro "witness_close" : tactic => `(tactic| (
  witness_split
  all_goals witness_split
  all_goals witness_split
  all_goals (try (repeat' split))
  all_goals (try subst_vars)
  all_goals first
    | contradiction
    | (solve_by_elim (maxDepth := 10) [Or.inl, Or.inr]; done)
    | (refine ex_keep (by assumption) _ _ ?_; solve_by_elim (maxDepth := 10) [Or.inl, Or.inr]; done)
    | (refine ⟨_, _, _, _, (by assumption), ?_⟩; witness_rest; done)
    | (refine ⟨_, _, _, _, log_keep (by assumption) (by assumption), ?_⟩; witness_rest; done)
    | (refine ⟨_, _, _, _, log_one, ?_⟩; witness_rest; done)
    | (refine ⟨_, _, _, _, log_second, ?_⟩; witness_rest; done)
    | (set_option maxHeartbeats 400000 in (simp_all; done))
    | (set_option maxHeartbeats 400000 in grind)))

end Raft

/-! ## Obligations stated by hand

A lemma's obligations assume the lemma and every lemma it is proved `using`. For the lemmas of
Leader Completeness, which use many others, normalising all of them for each goal takes minutes,
although most steps need none of the others and the rest a few of their invariants. So their
obligations are stated by hand (`Examples/Raft/Steps/`), and each keeps what it needs.

`raft_step T using P₁ … proves I₁ … at St.ev => tac` is the obligation of the lemma `T`
(proved `using P₁ …`, with invariants `I₁ …`) for a Server's step on `ev` in state `St`. `tac`
runs with the obligation's hypotheses introduced as `g i src dst pl hF hE hInv hnet hlog hi hst`
(no `pl` for an event without a payload), and with the premise `hInv` taken apart as well:
`hT : T g` and `h_Pⱼ : Pⱼ g`. `clear_premises` removes `hInv` and the `h_Pⱼ`, once the step
has taken what it needs of them. `raft_entry … at St` is the same for the entry of state `St`,
with `g m arg hF hE hInv`. `raft_frame … at St.ev …` (and `St.entry`) is for the steps on which
`T` carries over on its own.

These commands state theorems named like the obligations. Each file tags its theorems as manual
proofs in one command at its end (`raft_tag`): a tag written at a theorem makes Lean wait for
that theorem's proof before it reads on, and without it the proofs of a file start together. -/

namespace Raft
open PLean Std.WP

open Lean Elab Tactic in
/-- Remove the premise `hInv` and its parts `h_<lemma>` from the goal. -/
elab "clear_premises" : tactic => liftMetaTactic fun g => g.withContext do
  let ds := (← getLCtx).foldl (init := #[]) fun acc d => acc.push d
  let mut g := g
  for d in ds.reverse do
    if !d.isImplementationDetail &&
        (d.userName == `hInv || d.userName.toString.startsWith "h_") then
      g ← g.clear d.fvarId
  return [g]

open Lean in
/-- The name an identifier stands for, without the marks a macro's quotation adds to it. -/
def plainName (i : Ident) : Name := i.getId.eraseMacroScopes

/-- The events without a payload. -/
def noPayload : List Lean.Name :=
  [`eElectionTimeout, `eHeartbeatTimeout, `eClientRequest, `eAdvanceCommit, `eReset]

open Lean in
/-- `T g ∧ P₁ g ∧ …`, `PostInv "I₁" (I₁ g') ∧ …`, and the tactic that names the parts of
`hInv`. -/
def obligationParts (t : Ident) (ps invs : Array Ident) :
    MacroM (TSyntax `term × TSyntax `term × TSyntax `tactic) := do
  let all := (#[t] ++ ps).map fun p => mkIdent (plainName p)
  let invs := invs.map fun p => mkIdent (plainName p)
  let mut pre : TSyntax `term ← `($(all.back!) $(mkIdent `g))
  for p in all.pop.reverse do
    pre ← `($p $(mkIdent `g) ∧ $pre)
  let mut post : TSyntax `term ←
    `(PostInv $(Syntax.mkStrLit invs.back!.getId.toString) ($(invs.back!) $(mkIdent `g')))
  for iv in invs.pop.reverse do
    post ← `(PostInv $(Syntax.mkStrLit iv.getId.toString) ($iv $(mkIdent `g')) ∧ $post)
  let names : Array (TSyntax `term) :=
    #[⟨mkIdent `hT⟩] ++ ps.map fun p => ⟨mkIdent (Name.mkSimple ("h_" ++ (plainName p).toString))⟩
  let parts ← if ps.isEmpty then `(tactic| have $(mkIdent `hT) := $(mkIdent `hInv))
    else `(tactic| have ⟨$names,*⟩ := $(mkIdent `hInv))
  return (pre, post, parts)

open Lean in
/-- The state and the event of `St.ev`. -/
def stateEvent (h : Ident) : MacroM (Name × Name) := do
  match (plainName h).components with
  | [st, ev] => return (st, ev)
  | _ => Macro.throwErrorAt h "expected `State.event`"

open Lean in
/-- The name of the obligation of `T` at `St.ev` (or at the entry of `St`, for `St.entry`). -/
def obligationName (t h : Ident) : MacroM Ident := do
  let (st, ev) ← stateEvent h
  return mkIdent (`Server ++ st ++ ev.appendAfter ("_correct_" ++ (plainName t).toString))

open Lean in
set_option hygiene false in
scoped macro "raft_step " t:ident " using " ps:ident* " proves " invs:ident* " at " h:ident
    " => " tac:tacticSeq : command => do
  let (st, ev) ← stateEvent h
  let (pre, post, parts) ← obligationParts t ps invs
  let name ← obligationName t h
  let tag := mkIdent (`S ++ Name.mkSimple ("Server_" ++ st.toString))
  let handler := mkIdent (`Server ++ st ++ ev.appendAfter "_handler")
  let evc := mkIdent (`E ++ ev)
  if noPayload.contains ev then
    `(set_option maxHeartbeats 0 in
      theorem $name :
        ∀ (g : GW) (i : Nat) (src dst : MachineRef),
          Framework g → g.error = none → $pre →
          g.net i = some { src := src, dst := dst, ev := $evc } →
          g.log i = some { src := src, dst := dst, ev := $evc } →
          i < g.clock → (g.machines dst).state = some $tag →
          (g.machines dst).pending = none → (g.machines dst).waiting = none →
          (g.machines dst).halted = false →
          RunPost (fun g' ↦ $post) (GWorld.consume g i) dst (g.machines dst) $handler := by
        intro g i src dst hF hE hInv hnet hlog hi hst
        $parts:tactic
        ($tac))
  else
    let ty := mkIdent (ev.appendAfter "_payload")
    `(set_option maxHeartbeats 0 in
      theorem $name :
        ∀ (g : GW) (i : Nat) (src dst : MachineRef) (pl : $ty),
          Framework g → g.error = none → $pre →
          g.net i = some { src := src, dst := dst, ev := $evc pl } →
          g.log i = some { src := src, dst := dst, ev := $evc pl } →
          i < g.clock → (g.machines dst).state = some $tag →
          (g.machines dst).pending = none → (g.machines dst).waiting = none →
          (g.machines dst).halted = false →
          RunPost (fun g' ↦ $post) (GWorld.consume g i) dst (g.machines dst) ($handler pl) := by
        intro g i src dst pl hF hE hInv hnet hlog hi hst
        $parts:tactic
        ($tac))

open Lean in
set_option hygiene false in
scoped macro "raft_entry " t:ident " using " ps:ident* " proves " invs:ident* " at " st:ident
    " => " tac:tacticSeq : command => do
  let s := plainName st
  let (pre, post, parts) ← obligationParts t ps invs
  `(set_option maxHeartbeats 0 in
    theorem $(mkIdent (`Server ++ s ++ Name.mkSimple ("entry_correct_" ++ (plainName t).toString))) :
      ∀ (g : GW) (m : MachineRef) (arg : G),
        Framework g → g.error = none → $pre →
        (g.machines m).state = some $(mkIdent (`S ++ Name.mkSimple ("Server_" ++ s.toString))) →
        (g.machines m).pending = some arg → (g.machines m).halted = false →
        RunPost (fun g' ↦ $post) g m { g.machines m with pending := none }
          ($(mkIdent (`Server ++ s ++ `entry)) arg) := by
      intro g m arg hF hE hInv
      $parts:tactic
      ($tac))

open Lean in
/-- The steps (`St.ev`) and entries (`St.entry`) on which the lemma carries over on its own. -/
scoped macro "raft_frame " t:ident " using " ps:ident* " proves " invs:ident* " at " hs:ident*
    : command => do
  let mut cmds : Array (TSyntax `command) := #[]
  for h in hs do
    let (st, ev) ← stateEvent h
    if ev == `entry then
      cmds := cmds.push (← `(raft_entry $t using $ps* proves $invs* at $(mkIdent st) =>
        clear_premises
        pverify_auto))
    else
      cmds := cmds.push (← `(raft_step $t using $ps* proves $invs* at $h =>
        clear_premises
        pverify_auto))
  return ⟨mkNullNode cmds⟩

open Lean in
/-- Tag the obligations of `T` at `St.ev …` (and `St.entry`) as manual proofs. -/
scoped macro "raft_tag " t:ident " at " hs:ident* : command => do
  let mut names : Array Ident := #[]
  for h in hs do
    names := names.push (← obligationName t h)
  `(attribute [pverifyProof] $names*)

/-! ## The invariants of each lemma

`L.inv : L g → inv g`, for each invariant `inv` of a lemma `L`. -/

open Lean in
/-- `projections L : inv₁ … invₙ` declares `L.invᵢ`, the `i`-th conjunct of `L g`. -/
local macro "projections " lem:ident " : " invs:ident* : command => do
  let n := invs.size
  let mut cmds : Array (TSyntax `command) := #[]
  for j in [0:n] do
    let mut t : TSyntax `term ← `(h)
    for _ in [0:j] do
      t ← `(($t).2)
    if j + 1 < n then
      t ← `(($t).1)
    let name := mkIdent (lem.getId ++ invs[j]!.getId)
    cmds := cmds.push (← `(theorem $name {g : GW} (h : $lem g) : $(invs[j]!) g := $t))
  return ⟨mkNullNode cmds⟩

projections config : servers_are servers_all servers_nonempty rv_routing rvr_routing ae_routing aer_routing elected_routing
projections logs : log_len log_keys log_full
projections votes : vote_term vote_recorded vote_unique
projections tally : votes_in_servers votes_term votes_voted votes_owner votes_disjoint leader_quorum
projections quorum : quorum_intersection
projections records : elected_quorum elected_voters elected_voter_term elected_voted elected_owner elected_disjoint elected_leader_term elected_not_candidate elected_unique leader_elected
projections election_safety : unique_leader
projections defs : last_term_some last_term_none agree_mem
projections roles : term_nonneg role_term
projections log_terms : log_term_pos log_term_bound ae_shape
projections log_matching : logs_match ae_matching ae_matching_prev ae_pair
projections owns : leader_owns ae_leader_owns entry_elected ae_elected elog_owns elog_entry_elected
projections elogs : cand_log_lower elog_lower elog_nonneg elog_keys ae_mono log_mono vote_target_term rv_term rv_cand_log
projections extension : ext tblock elog_match leader_extends leader_tail ae_record ae_elog ae_elog_tail ae_ext ae_ext_prev ae_ext_tail ae_matching_elog ae_matching_elog_prev
projections acks : ae_sender ack_target ack_term ae_from_leader ack_correct ack_keys match_acked
projections carries : ack_survives vote_carries elect_carries votes_from_reply
projections commits : commit_quorum commit_agree commit_card commit_term commit_record commit_leader commit_not_in_elog committed_in_elections
projections leader_completeness : leader_complete
projections state_machine_safety : committed_unique

scoped macro "records_step " h:ident " => " tac:tacticSeq : command =>
  `(raft_step records using config votes tally quorum
      proves elected_quorum elected_voters elected_voter_term elected_voted elected_owner elected_disjoint elected_leader_term elected_not_candidate elected_unique leader_elected
      at $h => $tac)

scoped macro "records_entry " st:ident " => " tac:tacticSeq : command =>
  `(raft_entry records using config votes tally quorum
      proves elected_quorum elected_voters elected_voter_term elected_voted elected_owner elected_disjoint elected_leader_term elected_not_candidate elected_unique leader_elected
      at $st => $tac)

scoped macro "records_frame " hs:ident* : command =>
  `(raft_frame records using config votes tally quorum
      proves elected_quorum elected_voters elected_voter_term elected_voted elected_owner elected_disjoint elected_leader_term elected_not_candidate elected_unique leader_elected
      at $hs*)

scoped macro "records_tag " hs:ident* : command => `(raft_tag records at $hs*)

scoped macro "owns_step " h:ident " => " tac:tacticSeq : command =>
  `(raft_step owns using config logs log_matching election_safety records tally quorum
      proves leader_owns ae_leader_owns entry_elected ae_elected elog_owns elog_entry_elected
      at $h => $tac)

scoped macro "owns_entry " st:ident " => " tac:tacticSeq : command =>
  `(raft_entry owns using config logs log_matching election_safety records tally quorum
      proves leader_owns ae_leader_owns entry_elected ae_elected elog_owns elog_entry_elected
      at $st => $tac)

scoped macro "owns_frame " hs:ident* : command =>
  `(raft_frame owns using config logs log_matching election_safety records tally quorum
      proves leader_owns ae_leader_owns entry_elected ae_elected elog_owns elog_entry_elected
      at $hs*)

scoped macro "owns_tag " hs:ident* : command => `(raft_tag owns at $hs*)

scoped macro "extension_step " h:ident " => " tac:tacticSeq : command =>
  `(raft_step extension using logs log_terms log_matching elogs owns records election_safety config tally quorum
      proves ext tblock elog_match leader_extends leader_tail ae_record ae_elog ae_elog_tail ae_ext ae_ext_prev ae_ext_tail ae_matching_elog ae_matching_elog_prev
      at $h => $tac)

scoped macro "extension_entry " st:ident " => " tac:tacticSeq : command =>
  `(raft_entry extension using logs log_terms log_matching elogs owns records election_safety config tally quorum
      proves ext tblock elog_match leader_extends leader_tail ae_record ae_elog ae_elog_tail ae_ext ae_ext_prev ae_ext_tail ae_matching_elog ae_matching_elog_prev
      at $st => $tac)

scoped macro "extension_frame " hs:ident* : command =>
  `(raft_frame extension using logs log_terms log_matching elogs owns records election_safety config tally quorum
      proves ext tblock elog_match leader_extends leader_tail ae_record ae_elog ae_elog_tail ae_ext ae_ext_prev ae_ext_tail ae_matching_elog ae_matching_elog_prev
      at $hs*)

scoped macro "extension_tag " hs:ident* : command => `(raft_tag extension at $hs*)

scoped macro "carries_step " h:ident " => " tac:tacticSeq : command =>
  `(raft_step carries using logs log_terms log_matching elogs extension acks votes tally records config quorum defs owns
      proves ack_survives vote_carries elect_carries votes_from_reply
      at $h => $tac)

scoped macro "carries_entry " st:ident " => " tac:tacticSeq : command =>
  `(raft_entry carries using logs log_terms log_matching elogs extension acks votes tally records config quorum defs owns
      proves ack_survives vote_carries elect_carries votes_from_reply
      at $st => $tac)

scoped macro "carries_frame " hs:ident* : command =>
  `(raft_frame carries using logs log_terms log_matching elogs extension acks votes tally records config quorum defs owns
      proves ack_survives vote_carries elect_carries votes_from_reply
      at $hs*)

scoped macro "carries_tag " hs:ident* : command => `(raft_tag carries at $hs*)

scoped macro "commits_step " h:ident " => " tac:tacticSeq : command =>
  `(raft_step commits using logs acks carries records election_safety quorum extension config tally defs elogs
      proves commit_quorum commit_agree commit_card commit_term commit_record commit_leader commit_not_in_elog committed_in_elections
      at $h => $tac)

scoped macro "commits_entry " st:ident " => " tac:tacticSeq : command =>
  `(raft_entry commits using logs acks carries records election_safety quorum extension config tally defs elogs
      proves commit_quorum commit_agree commit_card commit_term commit_record commit_leader commit_not_in_elog committed_in_elections
      at $st => $tac)

scoped macro "commits_frame " hs:ident* : command =>
  `(raft_frame commits using logs acks carries records election_safety quorum extension config tally defs elogs
      proves commit_quorum commit_agree commit_card commit_term commit_record commit_leader commit_not_in_elog committed_in_elections
      at $hs*)

scoped macro "commits_tag " hs:ident* : command => `(raft_tag commits at $hs*)

scoped macro "leader_completeness_step " h:ident " => " tac:tacticSeq : command =>
  `(raft_step leader_completeness using commits extension records election_safety config tally quorum carries acks defs logs
      proves leader_complete
      at $h => $tac)

scoped macro "leader_completeness_entry " st:ident " => " tac:tacticSeq : command =>
  `(raft_entry leader_completeness using commits extension records election_safety config tally quorum carries acks defs logs
      proves leader_complete
      at $st => $tac)

scoped macro "leader_completeness_frame " hs:ident* : command =>
  `(raft_frame leader_completeness using commits extension records election_safety config tally quorum carries acks defs logs
      proves leader_complete
      at $hs*)

scoped macro "leader_completeness_tag " hs:ident* : command => `(raft_tag leader_completeness at $hs*)

scoped macro "state_machine_safety_step " h:ident " => " tac:tacticSeq : command =>
  `(raft_step state_machine_safety using leader_completeness commits elogs acks carries records election_safety defs
      proves committed_unique
      at $h => $tac)

scoped macro "state_machine_safety_entry " st:ident " => " tac:tacticSeq : command =>
  `(raft_entry state_machine_safety using leader_completeness commits elogs acks carries records election_safety defs
      proves committed_unique
      at $st => $tac)

scoped macro "state_machine_safety_frame " hs:ident* : command =>
  `(raft_frame state_machine_safety using leader_completeness commits elogs acks carries records election_safety defs
      proves committed_unique
      at $hs*)

scoped macro "state_machine_safety_tag " hs:ident* : command => `(raft_tag state_machine_safety at $hs*)


end Raft
