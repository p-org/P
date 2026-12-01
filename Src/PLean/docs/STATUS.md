# PLean — Status

Current snapshot. Refresh when a phase flips or a major work item lands.
[`ROADMAP.md`](ROADMAP.md) lists the phases and what is next.

## At a glance

| Phase | Status | Notes |
|---|---|---|
| P0 Toolchain | ☑ | Lean v4.36.0; lean-crush is the only dependency |
| P1 Prototype | ☑ | |
| P2 Semantics library | ☑ | metatheory proved, no `sorry` |
| P3 Code generation | ☑ | `receive` as a top-level statement of a handler / entry body |
| P4 Obligations | ☑ | counterexamples for obligations that are not proved; parallel, incremental runs; manual proofs |
| P5 Ports | ☑ | every example verifies |
| P6 Explicit-state BMC | ☐ | backlog |

## Closure

Every obligation of every example is proved. Those not counted under
"With an SMT solver" were closed by `vcgen` and normalisation (or their
goals are hypotheses). "Trusted" obligations were proved by the solver
but its proof could not be replayed in Lean; both have checked proofs too
(RingLeader's with `pverify.trust "reconstruct"`, PingPongAuto's by hand).
Times are the wall-clock time of checking the example's file, ten
obligations at a time on one machine: from an empty proof cache, and
again with nothing changed (every proof replayed through the kernel).

| Example | Obligations | With an SMT solver | Trusted | From scratch | Again |
|---|---|---|---|---|---|
| [`PingPongTrivial`](../Examples/PingPongTrivial.lean) | 8 | 3 | 0 | 2 s | 1 s |
| [`PingPongAuto`](../Examples/PingPongAuto.lean) | 16 | 13 | 1 | 6 s | 1 s |
| [`DistributedLock`](../Examples/DistributedLock.lean) | 11 | 9 | 0 | 5 s | 2 s |
| [`ShardedKV`](../Examples/ShardedKV.lean) | 15 | 13 | 0 | 5 s | 2 s |
| [`LockServer`](../Examples/LockServer.lean) | 36 | 32 | 0 | 14 s | 2 s |
| [`RingLeader`](../Examples/RingLeader.lean) | 24 | 22 | 1 | 18 s | 5 s |
| [`Consensus`](../Examples/Consensus.lean) | 34 | 30 | 0 | 13 s | 5 s |
| [`TwoPhaseCommit`](../Examples/TwoPhaseCommit.lean) | 203 | 184 | 0 | 20 s | 7 s |
| [`ClockBound`](../Examples/ClockBound.lean) | 118 | 115 | 0 | 66 s | 8 s |
| [`Paxos`](../Examples/Paxos.lean) | 337 | 322 | 0 | 136 s | 26 s |
| [`FlexiblePaxos`](../Examples/FlexiblePaxos.lean) | 298 | 284 | 0 | 102 s | 21 s |
| [`MultiPaxos`](../Examples/MultiPaxos.lean) | 203 | 195 | 0 | 292 s | 122 s |
| [`EPaxos`](../Examples/EPaxos.lean) | 1146 | see below | 0 | about 2.5 h | 21 min |
| [`Raft`](../Examples/Raft.lean) | 681 | see below | 38 | about 2 h | 4 min |

After an edit, only what it affects is proved again. Adding an invariant
to ClockBound's `topology` lemma sends 8 goals to the solver and takes
28 s; the rest is `vcgen` and normalisation of the obligations that
assume `topology`, whose other goals are reused. Removing it again sends
none (28 s).

Of the examples in the table, Paxos, FlexiblePaxos, MultiPaxos, EPaxos and
Raft (below) have manual proofs. Paxos has four. One is that two majorities share
an Acceptor
(`sizeof` is opaque to the solvers), a base case proved from
`PSet.quorum_intersect`. The other three are the steps in which a Proposer
completes a majority: each is a lemma about one world, proved by hand, that
the obligation hands to `pverify_auto`. FlexiblePaxos has two of that kind,
the steps in which a Proposer completes a phase-1 or a phase-2 quorum. Its
initial worlds assume that quorums of the two phases intersect and that
ballots are distinct, so neither needs a proof. MultiPaxos has five: the
steps in which a Proposer completes a majority of promises, proposes at a
slot, or completes a majority of votes, and the two obligations of the step
that merges a promise's votes into the ones recovered so far. Most of its
"Again" time goes to those five, since a manual proof is elaborated afresh
each time (`#pverify` itself takes 4 s). MultiPaxos is also the first
example with invariants about the values in maps and with sets stored in a
map. Its "From scratch" time is with the proof cache on and empty, where
about 40 obligations reuse goals proved for another target in the same run. With the
cache off (`pverify.cache false`) one earlier run did not finish in 50
minutes; at the end one Lean thread was in `simp` with no solver running,
and which obligation it was on was not tracked down.

EPaxos (EPaxos\*, the corrected Egalitarian Paxos of Ryabinin, Gotsman and
Sutra, OPODIS 2025: the commit and the recovery protocol, with Agreement
and Visibility, the paper's Invariants 1 and 2, as the safety properties)
is of another size, and is built differently. Its 264 invariants are in 46
lemmas and theorems, most of them proved `using` others. With all the
premises of a lemma, normalising an obligation takes minutes, so the
obligations of 35 lemmas, of the two theorems, and those that no handler
fails are stated by hand, each with the premises it needs: 846 of the 1146,
in the 48 modules under `Examples/EPaxos/Steps/`. They call `pverify_auto`,
so the solvers do nearly all of them. The steps that propose or decide take
the argument for Agreement, which is proved by hand as lemmas about one
world (`Examples/EPaxos/Agreement.lean`, about 1,700 lines), in place of the
invariants, and the steps that commit take the argument for Visibility
(`Examples/EPaxos/Visibility.lean`, about 1,200 lines). The solvers do not
carry the decisions that `vorder` and `vdecided` name over a step: the
obligations of `vorder`, and six of `vdecided`, prove instead what the step
changes, and a lemma the rest (`RunPost.mono`). Three base cases are
proved by hand as well, and the other 297 obligations are left to
`#pverify`.

Its times are for 16 cores, and from nothing they add up to about two and
a half hours. The step modules take 72 minutes with twelve of them built
at a time (`LEAN_NUM_THREADS=12 lake build Examples.EPaxos`; the steps of
one module are checked one after the other, and the modules take 5 to 35
minutes each). The 297 automatic obligations take under an hour from an
empty proof cache. `Examples/EPaxos.lean` itself takes 21 minutes when the
cache has them, nearly all of it the kernel checking again what the
hand-stated obligations rest on. The other times are from before the proof
of Visibility: its six step modules take 12 minutes built together (6 to 12
minutes each).

No obligation trusts the solver: `EPaxos.safe`, `EPaxos.safety_holds` and
`EPaxos.visible_holds` depend on Lean's three axioms only. Fifteen
obligations used to: eleven steps of `witnesses` and one of `vwitness`,
whose invariants conclude that a message was sent, one of `votes` and two
of `recovery`. The solvers prove them, but crush cannot replay 22 of their
goals: 17 that a message was sent (an existential over the message's
index, ends and payload), 3 equalities of keys, and 2 that need a phase's
four cases. The modules that state them check proofs only
(`pverify.trust "reconstruct"`, so that `pverify_auto` leaves those goals
open), and the tactics of `Examples/EPaxos/Witness.lean` close them
(`witness_close`, `split_close`). Ten of the fifteen were automatic, and
are now stated by hand in `Steps/Witnesses_2.lean` to `Witnesses_5.lean`.
Those four modules take 14 to 20 minutes each, built together. The proof
assumes the bound of the paper's
baseline protocol, `n ≥ max {2e + f + 1, 2f + 1}`; the header of
`Examples/EPaxos/Model.lean` lists this and the other deviations from the
paper.

Raft (after P's `Tutorial/6_Raft` and the TLA+ specification `raft.tla`) proves
Election Safety, Log Matching, Leader Completeness, and State Machine Safety for
the entries Leaders commit. Its 104 invariants are in 19 lemmas and theorems,
with ghost records of the elections won (with the winner's log), of the commits
(with the majority that acknowledged them), and of the follower's log in each
acknowledgement. The obligations of the five lemmas behind Leader Completeness,
and those of the step in which a Candidate completes a majority, are stated by
hand with the premises each needs: 154 of the 681, in the modules under
`Examples/Raft/Steps/`. The protocol's argument is proved by hand as lemmas
about one world (`Examples/Raft/Lemmas.lean`): a Candidate that completes a
majority is the first to win its term, a vote carries the voter's acknowledged
entries to a Candidate whose log is at least as up to date, a commit is in every
later election (by induction on terms), and a new Leader holds every committed
entry. A Leader's `eHeartbeatTimeout` step is proved for the lemma `extension`
by a frame transfer (`Examples/Raft/Transfer.lean`): left to the solvers with
the lemma's thirteen invariants it ran for hours, and the transfer takes 15 s.

38 obligations trust the solver: 30 of the lemma `acks`, whose `match_acked`
says that an acknowledgement was sent (an existential over a message, which
crush does not replay), and 8 large steps. `Raft.safe` and the four theorems
depend on Lean's three axioms and `Crush.crushSorry`. The step modules take
about 40 minutes built together (`LEAN_NUM_THREADS=4 lake build Examples.Raft`;
`Steps/Election.lean` is the longest). The automatic obligations took over an
hour with an empty proof cache, one of them
(`Follower.eAppendEntries_correct_log_matching`) an hour by itself, and
`Examples/Raft.lean` takes 4 minutes when the cache has them.

An obligation that is not proved is reported with a counterexample when
z3 finds one (see [`ProofSkill.md`](ProofSkill.md)).

## Document index

| Document | Purpose |
|---|---|
| [`CLAUDE.md`](../CLAUDE.md) | Build cookbook, conventions, surface keywords |
| [`ROADMAP.md`](ROADMAP.md) | What is next |
| [`ProofSkill.md`](ProofSkill.md) | Writing inductive invariants, diagnosing obligations |
| [`STYLE.md`](STYLE.md) | Source / proof / tactic style rules |
