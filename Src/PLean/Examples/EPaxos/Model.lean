/-
EPaxos: EPaxos*, the corrected Egalitarian Paxos of

  Fedor Ryabinin, Alexey Gotsman and Pierre Sutra. "Making Democracy Work: Fixing and
  Simplifying Egalitarian Paxos". OPODIS 2025, doi:10.4230/LIPIcs.OPODIS.2025.22; extended
  version: arXiv:2511.02743.

The model is the paper's commit protocol (Figure 3) and recovery protocol (Figure 5, with
the highlighted lines of the optimized protocol), read together with the authors' TLA+
specification of them, `EPaxosCommitWithRecovery.tla` by Alexandre Siret (an ancillary file
of the arXiv version). Line numbers in the comments are the paper's. The execution protocol
(Figure 1) is not modelled.

EPaxos* replaces the recovery of Egalitarian Paxos (Moraru, Andersen and Kaminsky, SOSP
2013). That protocol's TLA+ specification keeps one ballot per command where two are needed:

  Pierre Sutra. "On the correctness of Egalitarian Paxos". Information Processing Letters
  156, 2020; arXiv:1906.10917.

EPaxos* keeps both: `bal`, the ballot a replica takes part in, and `abal`, the ballot it
last accepted at.

Replicas agree, for each command, on its payload and on its dependencies: the conflicting
commands that are to be executed before it. A replica that gets a command from a client is
its initial coordinator. It gives the command an identifier, pre-accepts it with the
conflicting commands it knows as initial dependencies, and sends `PreAccept` to the others.
A replica that pre-accepts adds the conflicting commands it knows and answers `PreAcceptOK`
with the result. With answers from `n - f` replicas the coordinator decides:
- the fast path, when `n - e` of the answers are the initial dependencies: it commits the
  command with these;
- else the slow path: it proposes the union of the answers in `Accept`, and commits once
  `n - f` replicas answered `AcceptOK`.
A replica that suspects a coordinator recovers the command at a ballot it owns: it sends
`Recover`, and the others join the ballot and report their record (`RecoverOK`). With
`n - f` reports, it takes those of the highest `abal`, and
- commits a committed report's value (line 54), or proposes an accepted report's (line 55);
- else proposes `Nop` if the initial coordinator reported (line 56);
- else, if all but `e` of the reports are of records pre-accepted with the initial
  dependencies (line 57), the command may have taken the fast path. The replica asks the
  reporters to validate that value (`Validate`): each answers the set `I` of the commands
  it knows that conflict with the command, are not among its dependencies, and do not
  depend on it (`ValidateOK`). With no such command the replica proposes the value (line
  64); with a committed one, or one whose initial coordinator did not report while exactly
  `|Q| - e` reports are pre-accepted, it proposes `Nop` (line 66); otherwise it tells the
  others that it waits (`Waiting`), until the commands of `I` are committed (lines 70-73),
  one of them is found waiting too (line 74), or a report from outside the quorum settles
  the matter (line 76);
- else proposes `Nop` (line 80).

Encoding. A command identifier is `(rep, num)`: the initial coordinator and its count of
submitted commands. Payloads are `Int`: `0` is `⊥`, `1` is `Nop`, and clients submit other
values; `conf` is the conflict relation on these, `conflicts` extends it to `⊥` (conflicts
with nothing) and `Nop` (with everything). A replica's record of a command (`st`) is the
paper's `phase`, `bal`, `abal`, `cmd`, `initCmd`, `dep`, `initDep`; no record stands for the
initial values. A replica keeps the answers to what it coordinates per attempt, and the
record of an attempt is never reused: `pa` (the `PreAcceptOK`s of a command), `ac` (what it
proposed in the `Accept`s of a ballot, and the `AcceptOK`s), `rc` (a recovery: what lines
52-59 need from the `RecoverOK`s, the `ValidateOK`s, a late `RecoverOK`). Ballot 0 belongs
to the initial coordinator, ballot `b ≥ 1` to `ballotOwner b`. The steps the TLA+ takes for
some replica and command (`HandlePreAcceptOK`, `HandleAcceptOK`, `StartRecover`,
`HandleRecoverOK`, `HandleValidateOK`, and the cases of `HandlePostWaiting`) are events an
`Env` machine sends, with the command, the ballot or the entry of `I` they are about; `Env`
also submits commands. An `Env` sends one message, of any of these kinds; an initial world
has any number of `Env` machines, with any values, and a message is delivered at any time or
never. A replica counts its own answer at once and also sends it to itself, as the TLA+ keeps
it among the messages.

Ghost state, for the proof only: the `out` of a recovery is the line of Figure 5 that ended
it, `wit`, `wbal` and `wwit` what that line was about, `vfrom` and `lfrom` who sent the
reports it kept; an entry of `I` has the `abal` of the record it is about; a `Waiting` has
the ballot of the recovery.

Initial worlds assume: `replicas` is the set of Replica machines, with empty maps; an `Env`
names a replica; and the bound on the number of replicas, `n ≥ max {2e + f + 1, 2f + 1}`.
The parameters `f` (`maxFail`) and `e` (`fastFail`), `ballotOwner` and `conf` are otherwise
arbitrary.

Safety is the paper's Invariants 1 and 2, the two invariants the TLA+ checks:
- `agreement` (Invariant 1, the TLA+'s `Agreement`): two replicas that committed a command
  hold the same payload and the same dependencies for it;
- `visibility` (Invariant 2, the TLA+'s `Visibility`): of two commands committed with
  conflicting payloads other than `Nop`, one is among the dependencies of the other.
The paper derives from the two the Consistency of the execution protocol (Figure 1, §D.2),
which is not modelled.

Deviations from the paper and its TLA+:
- The bound on `n` is that of the paper's baseline protocol (Theorem 10), although the model
  has the optimized protocol's lines: the proof covers the optimized protocol for these `n`
  only, a part of what Theorem 14 covers (`n ≥ max {2e + f - 1, 2f + 1}`). The proof below
  shows that a command conflicting with one that has its fast quorum, and outside its
  dependencies, never passes line 57; that needs `n - f > 2e`. At the smaller bound the
  paper's argument is by induction on the length of the execution, which this proof does
  not have.
- A replica that has accepted or committed a command ignores a `Validate` for it. The paper
  shows that such a replica gets none (Proposition 17, case (ii)): the coordinator waits for
  every `ValidateOK` before it proposes, and sends one `Validate` to each replica. That a
  loop sends one message to each cannot be stated in a loop invariant here, hence the guard.
- A coordinator that has itself committed the command does not propose at lines 55-80; the
  TLA+ has the same guard (`ApplyAccept`).
- Any replica may recover any command, known to it or not (the TLA+ asks that it has seen
  the command), any number of times, at any ballot it owns above its own.
- A late `RecoverOK` (line 76) is for the recovery's ballot, as in the paper; the TLA+ does
  not compare ballots there.
- A coordinator decides from the answers delivered to it. The TLA+ reads every answer sent
  so far; delivering them all first gives its behaviours.

Proof. The invariants are in small lemmas, one kind of fact each:
- who holds an attempt's record (`owners`, `stages`);
- what records and messages carry (`records`): a command's initial payload and dependencies
  are those its initial coordinator holds (`preaccepts`, `validations`, `inits`,
  `prereplies`, `candidates`), and so is every payload other than `⊥` and `Nop` (`values`,
  `payloads`, `kept`);
- what an answer says about its sender (`voters`, `votes`, `promises`, `repliers`);
- what a coordinator's record says about the answers (`phase1`, `recovery`, `evidence`,
  `waiting`, `entries`, `com_entries`), and how a recovery ended (`outcomes`, `validated`,
  `belated`, `invalidated`);
- where an accepted or a committed value comes from (`accepted`, `decisions`, `committed`,
  `reported`).
- for Visibility: who an `AcceptOK` answers (`vacc`); what a replica keeps of a command it
  validated (`vval`); the `ValidateOK`s a recovery counted, and what it kept of them (`vrc`,
  `vwitness`); what line 86 tells of two commands a replica pre-accepted or validated
  (`vorder`, with `invHas` for whether `I` has an entry for a command), and what line 72
  told a recovery that proposed at line 73 (`vdecided`).
`witnesses` has the invariants that conclude that a message exists. `ordering` is the
paper's Invariant 8. The theorem `safety` has, with `agreement`, the paper's Invariant 10
(`fast_proposed`) and Invariant 9 for a decided proposal (`decided_proposed`: decided once a
quorum accepted it, or copied from a committed record); Invariant 9 as the paper states it,
for a proposal a quorum accepted, is `commit_agrees` in `Examples/EPaxos/Agreement.lean`
(for a quorum of `AcceptOK`s delivered to the coordinator). The theorem `visible` has
Invariant 2.

Three points of style are for the solvers. A lemma has few invariants: an obligation is a
query for each invariant of its lemma and each path through the handler, with every
invariant of the lemma among the hypotheses, so a lemma of eighteen invariants costs about
five times what three lemmas of six do. A value is a payload and a set of dependencies, and
outside the theorem the two halves are separate invariants (`…_value` and `…_deps`); so are
a fact about a payload and one about the members of a set (`entry_rival` and
`entry_rival_deps`). A hypothesis that concludes both is instantiated for a goal about one
of them only. And the coordinator of a ballot is said to be among `replicas` (`…_leader`),
not to be a Replica machine: that would read the state of a machine the hypothesis computes,
for every record.

The argument is proved by hand, as lemmas about one world (`Examples/EPaxos/Agreement.lean`):
- the slow path (`slow_core`, `commit_agrees`, `recover_decided`): a recovery above a
  proposal that a quorum accepted holds an accepted or committed report of its value;
- the fast path (`fast_core`, Invariant 7; `fast_agrees`, Invariant 10): once `n - e`
  replicas pre-accepted a command with its initial dependencies, a recovery of it finds
  `|Q| - e` of them and validates that value, and no line proposes `Nop`. If the initial
  coordinator reported, its report is of an accepted or committed record (`fast_reply`),
  so line 56 does not apply. A command that would invalidate the recovery was not committed
  with another payload than `Nop` (`rival_not_proposed`, by induction on ballots over how
  its value was chosen: Proposition 17), has no recovery past line 57
  (`rival_not_validated`), and its initial coordinator reported (`inv_out_blocked`, Lemma
  11): each time, a replica would have pre-accepted both commands without either among the
  other's dependencies (`voters_disjoint`).
The obligations of `safety` for the steps that propose or commit take these lemmas in place
of the invariants, and the solvers do the rest (`Examples/EPaxos/Steps/Safety.lean`). The
obligations of the lemmas proved `using` others are stated in `Examples/EPaxos/Steps/` as
well, each with the premises it needs: with all of them, normalising an obligation's
hypotheses for each of its goals takes minutes. Where a step needs a chain of them (the
proposal a recovery records when it ends is the first at its ballot; what line 86 computes),
the chain is a lemma of `Examples/EPaxos/Basics.lean`.

Visibility is proved as the paper's §D.1 proves it, by hand, as lemmas about one world
(`Examples/EPaxos/Visibility.lean`). A decided value other than `Nop` has a root
(Propositions 17 and 18; `root_ac`, by induction on ballots): a quorum answered the command's
`PreAccept` with dependencies within it (the fast path, or the slow path at ballot 0), or a
recovery validated it and proposed it at line 64 or 73. Of two such values of conflicting
commands, a replica of both quorums relates them (`vis_core`): Invariant 8 when both are of
the first kind; otherwise the replica answered a `Validate` of one, and line 86 left the
other in `I` (then the recovery waited at line 73, until the other was decided with `Nop` or
with dependencies that have the first), or among the validated dependencies, or with initial
dependencies that have the first, or decided with `Nop` or such dependencies already
(`vorder`, `vdecided`). A decision is named in these invariants by an `AcceptOK` of its
ballot (`JDec`: the proposal at that ballot is decided, and with Agreement it is the value
of every decision). The obligations of `visible` for the steps that commit take `vis_new`
in place of the invariants (`Examples/EPaxos/Steps/Visible.lean`). The solvers do not carry
a decision named this way over a step (a message exists, and every replica's record at its
ballot is decided): the obligations of `vorder`, and six of `vdecided`, prove instead what
the step changes, and a lemma carries the invariants over it (`vord_transfer`,
`vdec_transfer`; `RunPost.mono`).
-/

import PLean

open PLean

pmodule EPaxos

  system s

  -- A command identifier: the replica that submitted it (`initCoord`), and a number.
  type tId = (rep : PLean.MachineRef, num : Int)

  enum tPhase { Initial, PreAccepted, Accepted, Committed }

  -- What a replica holds about a command. Payloads are `Int`: 0 is `⊥`, 1 is `Nop`.
  type tRec = (phase : tPhase, bal : Int, abal : Int, cmd : Int, initCmd : Int,
               dep : set[tId], initDep : set[tId])

  -- A command at a ballot.
  type tKey = (cid : tId, bal : Int)

  -- An entry of the set `I` of a `ValidateOK`: a command and whether it was committed.
  -- `bal` is a ghost: the `abal` of the committed record.
  type tInv = (cid : tId, com : Bool, bal : Int)

  -- `Waiting(id, k)`; `ballot` is a ghost, the ballot of the recovery that waits.
  type tWaiting = (ballot : Int, cid : tId, k : Int)

  -- The replies to a command's `PreAccept`s, at its initial coordinator.
  type tPa = (cmd : Int, deps : set[tId], acks : set[PLean.MachineRef],
              eqs : set[PLean.MachineRef], udeps : set[tId], done : Bool, fast : Bool)

  -- What a coordinator proposed at a ballot in its `Accept`s, and the replies.
  type tAc = (cmd : Int, deps : set[tId], acks : set[PLean.MachineRef], done : Bool)

  -- A recovery: the replies to its `Recover`s and `Validate`s. Ghosts: `vfrom` and `lfrom`
  -- sent the replies kept in `vcmd`, `vdeps` and `lcmd`, `ldeps`; `out` is the line of the
  -- paper's Figure 5 that ended the recovery, `wit` the entry of `I` that line is about,
  -- `wbal` the `abal` of the replica's record of that entry's command, and `wwit` the
  -- `Waiting` message of line 74.
  type tRc = (acks : set[PLean.MachineRef], bmax : Int, com : Bool, acc : Bool, vcmd : Int,
              vdeps : set[tId], vfrom : PLean.MachineRef, lead : Bool,
              pre : set[PLean.MachineRef], pany : Bool, pcmd : Int, pdeps : set[tId],
              stage : Int, vacks : set[PLean.MachineRef], inv : set[tInv], late : Bool,
              lphase : tPhase, lcmd : Int, ldeps : set[tId], lfrom : PLean.MachineRef,
              out : Int, wit : tInv, wbal : Int, wwit : tWaiting)

  type tPreAccept   = (sender : PLean.MachineRef, cid : tId, cmd : Int, deps : set[tId])
  type tPreAcceptOK = (sender : PLean.MachineRef, cid : tId, deps : set[tId])
  type tAccept      = (sender : PLean.MachineRef, ballot : Int, cid : tId, cmd : Int,
                       deps : set[tId])
  type tAcceptOK    = (sender : PLean.MachineRef, ballot : Int, cid : tId)
  type tCommit      = (ballot : Int, cid : tId, cmd : Int, deps : set[tId])
  type tRecover     = (sender : PLean.MachineRef, ballot : Int, cid : tId)
  type tRecoverOK   = (sender : PLean.MachineRef, ballot : Int, cid : tId, abal : Int,
                       cmd : Int, dep : set[tId], initDep : set[tId], phase : tPhase)
  type tValidate    = (sender : PLean.MachineRef, ballot : Int, cid : tId, cmd : Int,
                       deps : set[tId])
  type tValidateOK  = (sender : PLean.MachineRef, ballot : Int, cid : tId, inv : set[tInv])
  type tStart       = (cid : tId, ballot : Int)
  type tWaitCom     = (cid : tId, item : tInv)
  type tWaitWait    = (cid : tId, item : tInv, w : tWaiting)

  event eSubmit      : Int
  event ePreAccept   : tPreAccept
  event ePreAcceptOK : tPreAcceptOK
  event eAccept      : tAccept
  event eAcceptOK    : tAcceptOK
  event eCommit      : tCommit
  event eRecover     : tRecover
  event eRecoverOK   : tRecoverOK
  event eValidate    : tValidate
  event eValidateOK  : tValidateOK
  event eWaiting     : tWaiting
  -- The steps a replica takes once enough replies are in, or on a timeout.
  event eDecidePreAccept : tId
  event eDecideAccept    : tId
  event eStartRecover    : tStart
  event eDecideRecover   : tId
  event eDecideValidate  : tId
  -- The cases of line 69's `wait until`.
  event eWaitCommitted   : tWaitCom
  event eWaitClear       : tId
  event eWaitWaiting     : tWaitWait
  event eWaitLate        : tId

  function replicas    : set[PLean.MachineRef]
  function ballotOwner : Int → PLean.MachineRef
  -- `f` and `e` of the paper: the failures tolerated, and tolerated on the fast path.
  function maxFail  : Int
  function fastFail : Int
  -- The conflict relation on client commands.
  function conf : Int → Int → Bool

  function qsize : Int = (replicas.card : Int) - maxFail
  function fsize : Int = (replicas.card : Int) - fastFail

  -- The coordinator of a command at a ballot.
  function leader (i : tId) (b : Int) : PLean.MachineRef =
    if b = 0 then i.rep else ballotOwner b

  -- `⊥` conflicts with nothing, `Nop` with every command.
  function conflicts (a b : Int) : Bool =
    if a = 0 ∨ b = 0 then false else if a = 1 ∨ b = 1 then true else (conf a b || conf b a)

  function unionOf (a b : set[tId]) : set[tId] =
    b.support.foldl (fun (acc : set[tId]) (x : tId) => acc.add x) a
  function unionInv (a b : set[tInv]) : set[tInv] =
    b.support.foldl (fun (acc : set[tInv]) (x : tInv) => acc.add x) a

  -- The commands a replica knows that conflict with `c`.
  function conflictIds (m : map[tId, tRec]) (c : Int) : set[tId] =
    m.keySet.support.foldl
      (fun (acc : set[tId]) (x : tId) =>
        match m.get x with
        | some r => if conflicts r.cmd c then acc.add x else acc
        | none => acc)
      PLean.PSet.empty

  -- Line 86: the commands that invalidate, or may come to invalidate, the recovery of `i`
  -- with payload `c` and dependencies `d`.
  function invalidators (m : map[tId, tRec]) (i : tId) (c : Int) (d : set[tId]) : set[tInv] =
    m.keySet.support.foldl
      (fun (acc : set[tInv]) (x : tId) =>
        match m.get x with
        | some r =>
          if x ≠ i ∧ ¬ (x ∈ d) ∧
              (if r.phase = tPhase.Committed
               then r.cmd ≠ 1 ∧ ¬ (i ∈ r.dep) ∧ conflicts c r.cmd = true
               else r.initCmd ≠ 0 ∧ ¬ (i ∈ r.initDep) ∧ conflicts c r.initCmd = true)
          then acc.add { cid := x, com := decide (r.phase = tPhase.Committed), bal := r.abal }
          else acc
        | none => acc)
      PLean.PSet.empty

  function noInv (a : set[tInv]) : Bool = a.support.isEmpty
  function anyCom (a : set[tInv]) : Bool = a.support.any (fun (y : tInv) => y.com)
  function anyOut (a : set[tInv]) (q : set[PLean.MachineRef]) : Bool =
    a.support.any (fun (y : tInv) => !(q.mem y.cid.rep))
  -- Whether `a` has an entry for the command `x`.
  function invHas (a : set[tInv]) (x : tId) : Bool =
    a.support.any (fun (y : tInv) => decide (y.cid = x))
  -- Line 72: every command of `a` is committed, with `Nop` or depending on `i`.
  function allClear (m : map[tId, tRec]) (a : set[tInv]) (i : tId) : Bool =
    a.support.all (fun (y : tInv) =>
      match m.get y.cid with
      | some r => decide (r.phase = tPhase.Committed ∧ (r.cmd = 1 ∨ i ∈ r.dep))
      | none => false)

  machine Replica {
    var st    : map[tId, tRec]
    var next  : Int
    var pa    : map[tId, tPa]
    var ac    : map[tKey, tAc]
    var rc    : map[tKey, tRc]
    var waits : set[tWaiting]

    start state Run {

      -- submit(c), lines 8–10; the replica pre-accepts its own command (lines 12–17).
      on eSubmit (c : Int) {
        if c ≠ 0 ∧ c ≠ 1 then do
          var i : tId
          i = { rep := this.ref, num := next }
          next = next + 1
          if ¬ (i ∈ st) ∧ ¬ (i ∈ pa) then do
            var d : set[tId]
            d = conflictIds st c
            st[i] = { phase := tPhase.PreAccepted, bal := 0, abal := 0, cmd := c, initCmd := c,
                      dep := d, initDep := d }
            pa[i] = { cmd := c, deps := d, acks := PLean.PSet.empty.add this.ref,
                      eqs := PLean.PSet.empty.add this.ref, udeps := d, done := false,
                      fast := false }
            send this.ref, ePreAcceptOK, (sender = this.ref, cid = i, deps = d)
            foreach (x in replicas)
              invariant pre_accepts :
                new_sends e => e is ePreAccept ∧ e.target ∈ replicas ∧
                  (ePreAccept_payload_of e).sender = this.ref ∧
                  (ePreAccept_payload_of e).cid = i ∧
                  (ePreAccept_payload_of e).cmd = c ∧
                  (ePreAccept_payload_of e).deps = d ;
            {
              if x ≠ this.ref then do
                send x, ePreAccept, (sender = this.ref, cid = i, cmd = c, deps = d)
            }
      }

      -- Lines 11–18.
      on ePreAccept (m : tPreAccept) {
        var old : tRec
        old = { phase := tPhase.Initial, bal := 0, abal := 0, cmd := 0, initCmd := 0,
                dep := ∅, initDep := ∅ }
        if m.cid ∈ st then do
          old = st[m.cid]
        if old.bal = 0 ∧ old.phase = tPhase.Initial then do
          var d : set[tId]
          d = unionOf m.deps (conflictIds st m.cmd)
          st[m.cid] = { old with phase := tPhase.PreAccepted, cmd := m.cmd, initCmd := m.cmd,
                                 dep := d, initDep := m.deps }
          send m.sender, ePreAcceptOK, (sender = this.ref, cid = m.cid, deps = d)
      }

      on ePreAcceptOK (m : tPreAcceptOK) {
        if m.cid ∈ pa then do
          var a : tPa
          a = pa[m.cid]
          if ¬ a.done ∧ ¬ (m.sender ∈ a.acks) then do
            if m.deps == a.deps then do
              pa[m.cid] = { a with acks := a.acks.add m.sender, eqs := a.eqs.add m.sender,
                                   udeps := unionOf a.udeps m.deps }
            else do
              pa[m.cid] = { a with acks := a.acks.add m.sender,
                                   udeps := unionOf a.udeps m.deps }
      }

      -- Lines 19–25: the fast path, or the slow path.
      on eDecidePreAccept (i : tId) {
        if i ∈ pa ∧ i ∈ st then do
          var a : tPa
          a = pa[i]
          var r : tRec
          r = st[i]
          if ¬ a.done ∧ r.bal = 0 ∧ r.phase = tPhase.PreAccepted ∧
              (a.acks.card : Int) ≥ qsize then do
            if (a.eqs.card : Int) ≥ fsize then do
              pa[i] = { a with done := true, fast := true }
              st[i] = { r with abal := 0, dep := r.initDep, phase := tPhase.Committed }
              foreach (x in replicas)
                invariant commits :
                  new_sends e => e is eCommit ∧ e.target ∈ replicas ∧
                    (eCommit_payload_of e).ballot = 0 ∧
                    (eCommit_payload_of e).cid = i ∧
                    (eCommit_payload_of e).cmd = r.cmd ∧
                    (eCommit_payload_of e).deps = r.initDep ;
              {
                if x ≠ this.ref then do
                  send x, eCommit, (ballot = 0, cid = i, cmd = r.cmd, deps = r.initDep)
              }
            else do
              pa[i] = { a with done := true }
              st[i] = { r with abal := 0, dep := a.udeps, phase := tPhase.Accepted }
              ac[{ cid := i, bal := 0 }] = { cmd := r.cmd, deps := a.udeps,
                                             acks := PLean.PSet.empty.add this.ref,
                                             done := false }
              send this.ref, eAcceptOK, (sender = this.ref, ballot = 0, cid = i)
              foreach (x in replicas)
                invariant accepts :
                  new_sends e => e is eAccept ∧ e.target ∈ replicas ∧
                    (eAccept_payload_of e).sender = this.ref ∧
                    (eAccept_payload_of e).ballot = 0 ∧
                    (eAccept_payload_of e).cid = i ∧
                    (eAccept_payload_of e).cmd = r.cmd ∧
                    (eAccept_payload_of e).deps = a.udeps ;
              {
                if x ≠ this.ref then do
                  send x, eAccept,
                    (sender = this.ref, ballot = 0, cid = i, cmd = r.cmd, deps = a.udeps)
              }
      }

      -- Lines 26–33.
      on eAccept (m : tAccept) {
        var old : tRec
        old = { phase := tPhase.Initial, bal := 0, abal := 0, cmd := 0, initCmd := 0,
                dep := ∅, initDep := ∅ }
        if m.cid ∈ st then do
          old = st[m.cid]
        if old.bal ≤ m.ballot ∧ ¬ (old.bal = m.ballot ∧ old.phase = tPhase.Committed) then do
          st[m.cid] = { old with bal := m.ballot, abal := m.ballot, cmd := m.cmd,
                                 dep := m.deps, phase := tPhase.Accepted }
          send m.sender, eAcceptOK, (sender = this.ref, ballot = m.ballot, cid = m.cid)
      }

      on eAcceptOK (m : tAcceptOK) {
        var k : tKey
        k = { cid := m.cid, bal := m.ballot }
        if k ∈ ac then do
          var a : tAc
          a = ac[k]
          if ¬ a.done then do
            ac[k] = { a with acks := a.acks.add m.sender }
      }

      -- Lines 34–36.
      on eDecideAccept (i : tId) {
        if i ∈ st then do
          var r : tRec
          r = st[i]
          var k : tKey
          k = { cid := i, bal := r.bal }
          if r.phase = tPhase.Accepted ∧ k ∈ ac then do
            var a : tAc
            a = ac[k]
            if ¬ a.done ∧ (a.acks.card : Int) ≥ qsize then do
              ac[k] = { a with done := true }
              st[i] = { r with abal := r.bal, phase := tPhase.Committed }
              foreach (x in replicas)
                invariant commits :
                  new_sends e => e is eCommit ∧ e.target ∈ replicas ∧
                    (eCommit_payload_of e).ballot = r.bal ∧
                    (eCommit_payload_of e).cid = i ∧
                    (eCommit_payload_of e).cmd = r.cmd ∧
                    (eCommit_payload_of e).deps = r.dep ;
              {
                if x ≠ this.ref then do
                  send x, eCommit, (ballot = r.bal, cid = i, cmd = r.cmd, deps = r.dep)
              }
      }

      -- Lines 37–42.
      on eCommit (m : tCommit) {
        var old : tRec
        old = { phase := tPhase.Initial, bal := 0, abal := 0, cmd := 0, initCmd := 0,
                dep := ∅, initDep := ∅ }
        if m.cid ∈ st then do
          old = st[m.cid]
        if old.bal = m.ballot then do
          st[m.cid] = { old with abal := m.ballot, cmd := m.cmd, dep := m.deps,
                                 phase := tPhase.Committed }
      }

      -- recover(id), lines 43–45; the replica joins its own ballot (lines 47–49).
      on eStartRecover (p : tStart) {
        var old : tRec
        old = { phase := tPhase.Initial, bal := 0, abal := 0, cmd := 0, initCmd := 0,
                dep := ∅, initDep := ∅ }
        if p.cid ∈ st then do
          old = st[p.cid]
        var k : tKey
        k = { cid := p.cid, bal := p.ballot }
        if p.ballot ≥ 1 ∧ ballotOwner p.ballot = this.ref ∧ old.bal < p.ballot ∧
            ¬ (k ∈ rc) ∧ ¬ (k ∈ ac) then do
          st[p.cid] = { old with bal := p.ballot }
          rc[k] = { acks := PLean.PSet.empty.add this.ref, bmax := old.abal,
                    com := decide (old.phase = tPhase.Committed),
                    acc := decide (old.phase = tPhase.Accepted), vcmd := old.cmd,
                    vdeps := old.dep, vfrom := this.ref,
                    lead := decide (this.ref = p.cid.rep), pre := ∅, pany := false,
                    pcmd := 0, pdeps := ∅, stage := 0, vacks := ∅, inv := ∅,
                    late := false, lphase := tPhase.Initial, lcmd := 0, ldeps := ∅,
                    lfrom := this.ref, out := 0,
                    wit := { cid := p.cid, com := false, bal := 0 }, wbal := 0,
                    wwit := { ballot := 0, cid := p.cid, k := 0 } }
          if old.phase = tPhase.PreAccepted ∧ old.dep == old.initDep then do
            var a : tRc
            a = rc[k]
            rc[k] = { a with pre := PLean.PSet.empty.add this.ref, pany := true,
                             pcmd := old.cmd, pdeps := old.dep }
          send this.ref, eRecoverOK,
            (sender = this.ref, ballot = p.ballot, cid = p.cid, abal = old.abal,
             cmd = old.cmd, dep = old.dep, initDep = old.initDep, phase = old.phase)
          foreach (x in replicas)
            invariant recovers :
              new_sends e => e is eRecover ∧ e.target ∈ replicas ∧
                (eRecover_payload_of e).sender = this.ref ∧
                (eRecover_payload_of e).ballot = p.ballot ∧
                (eRecover_payload_of e).cid = p.cid ;
          {
            if x ≠ this.ref then do
              send x, eRecover, (sender = this.ref, ballot = p.ballot, cid = p.cid)
          }
      }

      -- Lines 46–49.
      on eRecover (m : tRecover) {
        var old : tRec
        old = { phase := tPhase.Initial, bal := 0, abal := 0, cmd := 0, initCmd := 0,
                dep := ∅, initDep := ∅ }
        if m.cid ∈ st then do
          old = st[m.cid]
        if old.bal < m.ballot then do
          st[m.cid] = { old with bal := m.ballot }
          send m.sender, eRecoverOK,
            (sender = this.ref, ballot = m.ballot, cid = m.cid, abal = old.abal,
             cmd = old.cmd, dep = old.dep, initDep = old.initDep, phase = old.phase)
      }

      -- The replies of a recovery: `bmax`, a committed or else an accepted reply at `bmax`
      -- (lines 52–55), whether the initial coordinator replied (line 56), and `R_max`
      -- (lines 57–59). A reply that comes after the quorum is kept for line 76.
      on eRecoverOK (m : tRecoverOK) {
        var k : tKey
        k = { cid := m.cid, bal := m.ballot }
        if k ∈ rc then do
          var a : tRc
          a = rc[k]
          if ¬ (m.sender ∈ a.acks) then do
            if a.stage = 0 then do
              let above : Bool := decide (m.abal > a.bmax)
              let level : Bool := decide (m.abal = a.bmax)
              let isCom : Bool := decide (m.phase = tPhase.Committed)
              let isAcc : Bool := decide (m.phase = tPhase.Accepted)
              let take : Bool :=
                above || (level && ((isCom && !a.com) || (isAcc && !a.com && !a.acc)))
              if m.phase = tPhase.PreAccepted ∧ m.dep == m.initDep then do
                rc[k] = { a with acks := a.acks.add m.sender,
                                 bmax := if above then m.abal else a.bmax,
                                 com := if above then isCom else (a.com || (level && isCom)),
                                 acc := if above then isAcc else (a.acc || (level && isAcc)),
                                 vcmd := if take then m.cmd else a.vcmd,
                                 vdeps := if take then m.dep else a.vdeps,
                                 vfrom := if take then m.sender else a.vfrom,
                                 lead := a.lead || decide (m.sender = m.cid.rep),
                                 pre := a.pre.add m.sender, pany := true,
                                 pcmd := if a.pany then a.pcmd else m.cmd,
                                 pdeps := if a.pany then a.pdeps else m.dep }
              else do
                rc[k] = { a with acks := a.acks.add m.sender,
                                 bmax := if above then m.abal else a.bmax,
                                 com := if above then isCom else (a.com || (level && isCom)),
                                 acc := if above then isAcc else (a.acc || (level && isAcc)),
                                 vcmd := if take then m.cmd else a.vcmd,
                                 vdeps := if take then m.dep else a.vdeps,
                                 vfrom := if take then m.sender else a.vfrom,
                                 lead := a.lead || decide (m.sender = m.cid.rep) }
            else if a.stage = 1 ∨ a.stage = 2 then do
              if m.phase = tPhase.Committed ∨ m.phase = tPhase.Accepted ∨
                  m.sender = m.cid.rep then do
                rc[k] = { a with late := true, lphase := m.phase, lcmd := m.cmd,
                                 ldeps := m.dep, lfrom := m.sender }
      }

      -- Lines 50–60 and 80.
      on eDecideRecover (i : tId) {
        if i ∈ st then do
          var r : tRec
          r = st[i]
          var k : tKey
          k = { cid := i, bal := r.bal }
          if k ∈ rc then do
            var a : tRc
            a = rc[k]
            if a.stage = 0 ∧ (a.acks.card : Int) ≥ qsize then do
              if a.com then do
                -- line 54
                ac[k] = { cmd := a.vcmd, deps := a.vdeps, acks := ∅, done := true }
                st[i] = { r with abal := r.bal, cmd := a.vcmd, dep := a.vdeps,
                                 phase := tPhase.Committed }
                rc[k] = { a with stage := 3, out := 54 }
                foreach (x in replicas)
                  invariant commits :
                    new_sends e => e is eCommit ∧ e.target ∈ replicas ∧
                      (eCommit_payload_of e).ballot = r.bal ∧
                      (eCommit_payload_of e).cid = i ∧
                      (eCommit_payload_of e).cmd = a.vcmd ∧
                      (eCommit_payload_of e).deps = a.vdeps ;
                {
                  if x ≠ this.ref then do
                    send x, eCommit, (ballot = r.bal, cid = i, cmd = a.vcmd, deps = a.vdeps)
                }
              else if a.acc ∨ a.lead ∨
                  ¬ (a.pany ∧ (a.pre.card : Int) ≥ (a.acks.card : Int) - fastFail) then do
                -- lines 55, 56 and 80
                if r.phase ≠ tPhase.Committed then do
                  let vc : Int := if a.acc then a.vcmd else 1
                  let vd : set[tId] := if a.acc then a.vdeps else ∅
                  ac[k] = { cmd := vc, deps := vd, acks := PLean.PSet.empty.add this.ref,
                            done := false }
                  st[i] = { r with abal := r.bal, cmd := vc, dep := vd,
                                   phase := tPhase.Accepted }
                  rc[k] = { a with stage := 3,
                                   out := if a.acc then 55 else if a.lead then 56 else 80 }
                  send this.ref, eAcceptOK, (sender = this.ref, ballot = r.bal, cid = i)
                  foreach (x in replicas)
                    invariant accepts :
                      new_sends e => e is eAccept ∧ e.target ∈ replicas ∧
                        (eAccept_payload_of e).sender = this.ref ∧
                        (eAccept_payload_of e).ballot = r.bal ∧
                        (eAccept_payload_of e).cid = i ∧
                        (eAccept_payload_of e).cmd = vc ∧
                        (eAccept_payload_of e).deps = vd ;
                  {
                    if x ≠ this.ref then do
                      send x, eAccept,
                        (sender = this.ref, ballot = r.bal, cid = i, cmd = vc, deps = vd)
                  }
              else do
                -- lines 57–60; the replica validates its own record (lines 82–87)
                if r.phase ≠ tPhase.Accepted ∧ r.phase ≠ tPhase.Committed then do
                  var iv : set[tInv]
                  iv = invalidators st i a.pcmd a.pdeps
                  st[i] = { r with cmd := a.pcmd, initCmd := a.pcmd, initDep := a.pdeps }
                  rc[k] = { a with stage := 1, vacks := PLean.PSet.empty.add this.ref,
                                   inv := iv }
                  send this.ref, eValidateOK,
                    (sender = this.ref, ballot = r.bal, cid = i, inv = iv)
                  foreach (x in a.acks)
                    invariant validates :
                      new_sends e => e is eValidate ∧ e.target ∈ a.acks ∧
                        (eValidate_payload_of e).sender = this.ref ∧
                        (eValidate_payload_of e).ballot = r.bal ∧
                        (eValidate_payload_of e).cid = i ∧
                        (eValidate_payload_of e).cmd = a.pcmd ∧
                        (eValidate_payload_of e).deps = a.pdeps ;
                  {
                    if x ≠ this.ref then do
                      send x, eValidate,
                        (sender = this.ref, ballot = r.bal, cid = i, cmd = a.pcmd,
                         deps = a.pdeps)
                  }
      }

      -- Lines 81–87. A replica that has accepted or committed the command ignores the
      -- message: the paper shows it then gets none (Proposition 17, case (ii)).
      on eValidate (m : tValidate) {
        var old : tRec
        old = { phase := tPhase.Initial, bal := 0, abal := 0, cmd := 0, initCmd := 0,
                dep := ∅, initDep := ∅ }
        if m.cid ∈ st then do
          old = st[m.cid]
        if old.bal = m.ballot ∧ old.phase ≠ tPhase.Accepted ∧
            old.phase ≠ tPhase.Committed then do
          var iv : set[tInv]
          iv = invalidators st m.cid m.cmd m.deps
          st[m.cid] = { old with cmd := m.cmd, initCmd := m.cmd, initDep := m.deps }
          send m.sender, eValidateOK,
            (sender = this.ref, ballot = m.ballot, cid = m.cid, inv = iv)
      }

      on eValidateOK (m : tValidateOK) {
        var k : tKey
        k = { cid := m.cid, bal := m.ballot }
        if k ∈ rc then do
          var a : tRc
          a = rc[k]
          if a.stage = 1 ∧ m.sender ∈ a.acks ∧ ¬ (m.sender ∈ a.vacks) then do
            rc[k] = { a with vacks := a.vacks.add m.sender, inv := unionInv a.inv m.inv }
      }

      -- Lines 61–68.
      on eDecideValidate (i : tId) {
        if i ∈ st then do
          var r : tRec
          r = st[i]
          var k : tKey
          k = { cid := i, bal := r.bal }
          if k ∈ rc then do
            var a : tRc
            a = rc[k]
            if a.stage = 1 ∧ (a.vacks.card : Int) ≥ (a.acks.card : Int) then do
              if noInv a.inv ∨ anyCom a.inv ∨
                  ((a.pre.card : Int) = (a.acks.card : Int) - fastFail ∧
                    anyOut a.inv a.acks) then do
                -- lines 63–66
                if r.phase ≠ tPhase.Committed then do
                  let vc : Int := if noInv a.inv then a.pcmd else 1
                  let vd : set[tId] := if noInv a.inv then a.pdeps else ∅
                  ac[k] = { cmd := vc, deps := vd, acks := PLean.PSet.empty.add this.ref,
                            done := false }
                  st[i] = { r with abal := r.bal, cmd := vc, dep := vd,
                                   phase := tPhase.Accepted }
                  rc[k] = { a with stage := 3,
                                   out := if noInv a.inv then 64
                                          else if anyCom a.inv then 65 else 66 }
                  send this.ref, eAcceptOK, (sender = this.ref, ballot = r.bal, cid = i)
                  foreach (x in replicas)
                    invariant accepts :
                      new_sends e => e is eAccept ∧ e.target ∈ replicas ∧
                        (eAccept_payload_of e).sender = this.ref ∧
                        (eAccept_payload_of e).ballot = r.bal ∧
                        (eAccept_payload_of e).cid = i ∧
                        (eAccept_payload_of e).cmd = vc ∧
                        (eAccept_payload_of e).deps = vd ;
                  {
                    if x ≠ this.ref then do
                      send x, eAccept,
                        (sender = this.ref, ballot = r.bal, cid = i, cmd = vc, deps = vd)
                  }
              else do
                -- line 68
                rc[k] = { a with stage := 2 }
                foreach (x in replicas)
                  invariant waitings :
                    new_sends e => e is eWaiting ∧ e.target ∈ replicas ∧
                      (eWaiting_payload_of e).ballot = r.bal ∧
                      (eWaiting_payload_of e).cid = i ∧
                      (eWaiting_payload_of e).k = (a.pre.card : Int) ;
                {
                  if x ≠ this.ref then do
                    send x, eWaiting, (ballot = r.bal, cid = i, k = (a.pre.card : Int))
                }
      }

      on eWaiting (m : tWaiting) {
        if m.k > (replicas.card : Int) - maxFail - fastFail then do
          waits += (m)
      }

      -- Lines 70–71: the command of an entry of `I` has been committed, and invalidates.
      on eWaitCommitted (p : tWaitCom) {
        if p.cid ∈ st ∧ p.item.cid ∈ st then do
          var r : tRec
          r = st[p.cid]
          var rx : tRec
          rx = st[p.item.cid]
          var k : tKey
          k = { cid := p.cid, bal := r.bal }
          if k ∈ rc then do
            var a : tRc
            a = rc[k]
            if a.stage = 2 ∧ p.item ∈ a.inv ∧ rx.phase = tPhase.Committed ∧ rx.cmd ≠ 1 ∧
                ¬ (p.cid ∈ rx.dep) ∧ r.phase ≠ tPhase.Committed then do
              ac[k] = { cmd := 1, deps := ∅, acks := PLean.PSet.empty.add this.ref,
                        done := false }
              st[p.cid] = { r with abal := r.bal, cmd := 1, dep := ∅,
                                   phase := tPhase.Accepted }
              rc[k] = { a with stage := 3, out := 71, wit := p.item, wbal := rx.abal }
              send this.ref, eAcceptOK, (sender = this.ref, ballot = r.bal, cid = p.cid)
              foreach (x in replicas)
                invariant accepts :
                  new_sends e => e is eAccept ∧ e.target ∈ replicas ∧
                    (eAccept_payload_of e).sender = this.ref ∧
                    (eAccept_payload_of e).ballot = r.bal ∧
                    (eAccept_payload_of e).cid = p.cid ∧
                    (eAccept_payload_of e).cmd = 1 ∧
                    (eAccept_payload_of e).deps = (∅ : set[tId]) ;
              {
                if x ≠ this.ref then do
                  send x, eAccept,
                    (sender = this.ref, ballot = r.bal, cid = p.cid, cmd = 1, deps = ∅)
              }
      }

      -- Lines 72–73: the commands of `I` are committed, and none invalidates.
      on eWaitClear (i : tId) {
        if i ∈ st then do
          var r : tRec
          r = st[i]
          var k : tKey
          k = { cid := i, bal := r.bal }
          if k ∈ rc then do
            var a : tRc
            a = rc[k]
            if a.stage = 2 ∧ allClear st a.inv i ∧ r.phase ≠ tPhase.Committed then do
              ac[k] = { cmd := a.pcmd, deps := a.pdeps, acks := PLean.PSet.empty.add this.ref,
                        done := false }
              st[i] = { r with abal := r.bal, cmd := a.pcmd, dep := a.pdeps,
                               phase := tPhase.Accepted }
              rc[k] = { a with stage := 3, out := 73 }
              send this.ref, eAcceptOK, (sender = this.ref, ballot = r.bal, cid = i)
              foreach (x in replicas)
                invariant accepts :
                  new_sends e => e is eAccept ∧ e.target ∈ replicas ∧
                    (eAccept_payload_of e).sender = this.ref ∧
                    (eAccept_payload_of e).ballot = r.bal ∧
                    (eAccept_payload_of e).cid = i ∧
                    (eAccept_payload_of e).cmd = a.pcmd ∧
                    (eAccept_payload_of e).deps = a.pdeps ;
              {
                if x ≠ this.ref then do
                  send x, eAccept,
                    (sender = this.ref, ballot = r.bal, cid = i, cmd = a.pcmd, deps = a.pdeps)
              }
      }

      -- Lines 74–75: the recovery of the command of an entry of `I` waits too.
      on eWaitWaiting (p : tWaitWait) {
        if p.cid ∈ st then do
          var r : tRec
          r = st[p.cid]
          var k : tKey
          k = { cid := p.cid, bal := r.bal }
          if k ∈ rc then do
            var a : tRc
            a = rc[k]
            if a.stage = 2 ∧ p.item ∈ a.inv ∧ p.w ∈ waits ∧ p.w.cid = p.item.cid ∧
                r.phase ≠ tPhase.Committed then do
              ac[k] = { cmd := 1, deps := ∅, acks := PLean.PSet.empty.add this.ref,
                        done := false }
              st[p.cid] = { r with abal := r.bal, cmd := 1, dep := ∅,
                                   phase := tPhase.Accepted }
              rc[k] = { a with stage := 3, out := 75, wit := p.item, wwit := p.w }
              send this.ref, eAcceptOK, (sender = this.ref, ballot = r.bal, cid = p.cid)
              foreach (x in replicas)
                invariant accepts :
                  new_sends e => e is eAccept ∧ e.target ∈ replicas ∧
                    (eAccept_payload_of e).sender = this.ref ∧
                    (eAccept_payload_of e).ballot = r.bal ∧
                    (eAccept_payload_of e).cid = p.cid ∧
                    (eAccept_payload_of e).cmd = 1 ∧
                    (eAccept_payload_of e).deps = (∅ : set[tId]) ;
              {
                if x ≠ this.ref then do
                  send x, eAccept,
                    (sender = this.ref, ballot = r.bal, cid = p.cid, cmd = 1, deps = ∅)
              }
      }

      -- Lines 76–79: a `RecoverOK` came from outside the quorum.
      on eWaitLate (i : tId) {
        if i ∈ st then do
          var r : tRec
          r = st[i]
          var k : tKey
          k = { cid := i, bal := r.bal }
          if k ∈ rc then do
            var a : tRc
            a = rc[k]
            if a.stage = 2 ∧ a.late then do
              if a.lphase = tPhase.Committed then do
                ac[k] = { cmd := a.lcmd, deps := a.ldeps, acks := ∅, done := true }
                st[i] = { r with abal := r.bal, cmd := a.lcmd, dep := a.ldeps,
                                 phase := tPhase.Committed }
                rc[k] = { a with stage := 3, out := 77 }
                foreach (x in replicas)
                  invariant commits :
                    new_sends e => e is eCommit ∧ e.target ∈ replicas ∧
                      (eCommit_payload_of e).ballot = r.bal ∧
                      (eCommit_payload_of e).cid = i ∧
                      (eCommit_payload_of e).cmd = a.lcmd ∧
                      (eCommit_payload_of e).deps = a.ldeps ;
                {
                  if x ≠ this.ref then do
                    send x, eCommit, (ballot = r.bal, cid = i, cmd = a.lcmd, deps = a.ldeps)
                }
              else if r.phase ≠ tPhase.Committed then do
                let acc : Bool := decide (a.lphase = tPhase.Accepted)
                let vc : Int := if acc then a.lcmd else 1
                let vd : set[tId] := if acc then a.ldeps else ∅
                ac[k] = { cmd := vc, deps := vd, acks := PLean.PSet.empty.add this.ref,
                          done := false }
                st[i] = { r with abal := r.bal, cmd := vc, dep := vd,
                                 phase := tPhase.Accepted }
                rc[k] = { a with stage := 3, out := if acc then 78 else 79 }
                send this.ref, eAcceptOK, (sender = this.ref, ballot = r.bal, cid = i)
                foreach (x in replicas)
                  invariant accepts :
                    new_sends e => e is eAccept ∧ e.target ∈ replicas ∧
                      (eAccept_payload_of e).sender = this.ref ∧
                      (eAccept_payload_of e).ballot = r.bal ∧
                      (eAccept_payload_of e).cid = i ∧
                      (eAccept_payload_of e).cmd = vc ∧
                      (eAccept_payload_of e).deps = vd ;
                {
                  if x ≠ this.ref then do
                    send x, eAccept,
                      (sender = this.ref, ballot = r.bal, cid = i, cmd = vc, deps = vd)
                }
      }
    }
  }

  -- The environment: a client that submits a command to a replica, and the timeouts
  -- that ask the replica to take a step.
  machine Env {
    var replica : PLean.MachineRef
    var kind    : Int
    var cmd     : Int
    var cid     : tId
    var ballot  : Int
    var item    : tInv
    var w       : tWaiting

    -- One message, of the kind `kind` says: an initial world has any number of `Env`
    -- machines, with any values, so any of these arrives at any time, or never.
    start state Run {
      entry {
        if kind = 0 then do
          send replica, eSubmit, cmd
        else if kind = 1 then do
          send replica, eDecidePreAccept, cid
        else if kind = 2 then do
          send replica, eDecideAccept, cid
        else if kind = 3 then do
          send replica, eStartRecover, (cid = cid, ballot = ballot)
        else if kind = 4 then do
          send replica, eDecideRecover, cid
        else if kind = 5 then do
          send replica, eDecideValidate, cid
        else if kind = 6 then do
          send replica, eWaitCommitted, (cid = cid, item = item)
        else if kind = 7 then do
          send replica, eWaitClear, cid
        else if kind = 8 then do
          send replica, eWaitWaiting, (cid = cid, item = item, w = w)
        else do
          send replica, eWaitLate, cid
      }
    }
  }

  init-holds ∀ r : PLean.MachineRef, r ∈ replicas ↔ is_Replica r s
  init-holds ∀ (r : Replica) (i : tId), ¬ (i ∈ r.st)
  init-holds ∀ (r : Replica) (i : tId), ¬ (i ∈ r.pa)
  init-holds ∀ (r : Replica) (k : tKey), ¬ (k ∈ r.ac)
  init-holds ∀ (r : Replica) (k : tKey), ¬ (k ∈ r.rc)
  init-holds ∀ (r : Replica) (w : tWaiting), ¬ (w ∈ r.waits)
  init-holds ∀ v : Env, v.replica ∈ replicas

  init-holds 0 ≤ fastFail ∧ fastFail ≤ maxFail ∧ (replicas.card : Int) ≥ 2 * maxFail + 1 ∧
    (replicas.card : Int) ≥ 2 * fastFail + maxFail + 1

  -- The replicas, and what clients and timers name.
  Lemma config {
    invariant replicas_kind : ∀ r : PLean.MachineRef, r ∈ replicas ↔ is_Replica r s
    invariant env_replica : ∀ v : Env, v.replica ∈ replicas
  }

  -- Who sends a message that is answered, and who answers.
  Lemma senders {
    invariant preaccept_from : ∀ e : ePreAccept, sent e s → e.sender ∈ replicas
    invariant accept_from : ∀ e : eAccept, sent e s → e.sender ∈ replicas
    invariant recover_from : ∀ e : eRecover, sent e s → e.sender ∈ replicas
    invariant validate_from : ∀ e : eValidate, sent e s → e.sender ∈ replicas
    invariant preacceptok_from : ∀ e : ePreAcceptOK, sent e s → e.sender ∈ replicas
    invariant acceptok_from : ∀ e : eAcceptOK, sent e s → e.sender ∈ replicas
    invariant recoverok_from : ∀ e : eRecoverOK, sent e s → e.sender ∈ replicas
    invariant validateok_from : ∀ e : eValidateOK, sent e s → e.sender ∈ replicas
    invariant pa_acks :
      ∀ (r : Replica) (i : tId) (a : tPa) (x : PLean.MachineRef), r.pa[i]? = some a →
        x ∈ a.acks → x ∈ replicas
    invariant ac_acks :
      ∀ (r : Replica) (k : tKey) (a : tAc) (x : PLean.MachineRef), r.ac[k]? = some a →
        x ∈ a.acks → x ∈ replicas
    invariant rc_acks :
      ∀ (r : Replica) (k : tKey) (a : tRc) (x : PLean.MachineRef), r.rc[k]? = some a →
        x ∈ a.acks → x ∈ replicas
  }

  -- Every message goes to a replica.
  Lemma routing {
    invariant submit_to : ∀ e : eSubmit, sent e s → e.target ∈ replicas
    invariant preaccept_to : ∀ e : ePreAccept, sent e s → e.target ∈ replicas
    invariant preacceptok_to : ∀ e : ePreAcceptOK, sent e s → e.target ∈ replicas
    invariant accept_to : ∀ e : eAccept, sent e s → e.target ∈ replicas
    invariant acceptok_to : ∀ e : eAcceptOK, sent e s → e.target ∈ replicas
    invariant commit_to : ∀ e : eCommit, sent e s → e.target ∈ replicas
    invariant recover_to : ∀ e : eRecover, sent e s → e.target ∈ replicas
    invariant recoverok_to : ∀ e : eRecoverOK, sent e s → e.target ∈ replicas
    invariant validate_to : ∀ e : eValidate, sent e s → e.target ∈ replicas
    invariant validateok_to : ∀ e : eValidateOK, sent e s → e.target ∈ replicas
    invariant waiting_to : ∀ e : eWaiting, sent e s → e.target ∈ replicas
    invariant decide_preaccept_to : ∀ e : eDecidePreAccept, sent e s → e.target ∈ replicas
    invariant decide_accept_to : ∀ e : eDecideAccept, sent e s → e.target ∈ replicas
    invariant start_recover_to : ∀ e : eStartRecover, sent e s → e.target ∈ replicas
    invariant decide_recover_to : ∀ e : eDecideRecover, sent e s → e.target ∈ replicas
    invariant decide_validate_to : ∀ e : eDecideValidate, sent e s → e.target ∈ replicas
    invariant wait_committed_to : ∀ e : eWaitCommitted, sent e s → e.target ∈ replicas
    invariant wait_clear_to : ∀ e : eWaitClear, sent e s → e.target ∈ replicas
    invariant wait_waiting_to : ∀ e : eWaitWaiting, sent e s → e.target ∈ replicas
    invariant wait_late_to : ∀ e : eWaitLate, sent e s → e.target ∈ replicas
  }

  -- The paper's bound for the baseline protocol: n ≥ max {2e + f + 1, 2f + 1}.
  Lemma sizes {
    invariant bounds :
      0 ≤ fastFail ∧ fastFail ≤ maxFail ∧ (replicas.card : Int) ≥ 2 * maxFail + 1 ∧
        (replicas.card : Int) ≥ 2 * fastFail + maxFail + 1
  }

  -- What `leader` is.
  Lemma leaders {
    invariant leader_zero : ∀ i : tId, leader i 0 = i.rep
    invariant leader_owner : ∀ (i : tId) (b : Int), b ≠ 0 → leader i b = ballotOwner b
  }

  -- What `conflicts` is.
  Lemma conflict_facts {
    invariant conflicts_bot : ∀ c : Int, conflicts 0 c = false ∧ conflicts c 0 = false
    invariant conflicts_nop : ∀ c : Int, c ≠ 0 → conflicts 1 c = true ∧ conflicts c 1 = true
    invariant conflicts_symm : ∀ a b : Int, conflicts a b = conflicts b a
  }

  -- What `conflictIds` and `invalidators` compute. (What the unions compute is given to the
  -- solvers only at the steps that take one: as a fact about all sets it stalls them.)
  Lemma set_facts {
    invariant conflict_ids :
      ∀ (m : map[tId, tRec]) (c : Int) (x : tId) (r : tRec), m[x]? = some r →
        conflicts r.cmd c = true → x ∈ conflictIds m c
    invariant invalidators_known :
      ∀ (m : map[tId, tRec]) (i : tId) (c : Int) (d : set[tId]) (y : tInv),
        y ∈ invalidators m i c d → y.cid ∈ m
    invariant invalidators_sound :
      ∀ (m : map[tId, tRec]) (i : tId) (c : Int) (d : set[tId]) (y : tInv) (r : tRec),
        y ∈ invalidators m i c d → m[y.cid]? = some r →
        y.cid ≠ i ∧ ¬ (y.cid ∈ d) ∧ y.bal = r.abal ∧
        (y.com = true → r.phase = tPhase.Committed ∧ r.cmd ≠ 1 ∧ ¬ (i ∈ r.dep) ∧
          conflicts c r.cmd = true) ∧
        (y.com = false → r.phase ≠ tPhase.Committed ∧ r.initCmd ≠ 0 ∧ ¬ (i ∈ r.initDep) ∧
          conflicts c r.initCmd = true)
  }

  -- Who holds the replies of an attempt.
  Lemma owners {
    invariant pa_owner : ∀ (l : Replica) (i : tId), i ∈ l.pa → l.ref = i.rep
    invariant ac_owner :
      ∀ (l : Replica) (k : tKey), k ∈ l.ac → k.bal ≥ 0 ∧ l.ref = leader k.cid k.bal
    invariant rc_owner :
      ∀ (l : Replica) (k : tKey), k ∈ l.rc → k.bal ≥ 1 ∧ l.ref = leader k.cid k.bal
    invariant ac_start : ∀ (l : Replica) (k : tKey), k ∈ l.ac → k.bal = 0 → k.cid ∈ l.pa
    invariant ac_recovery : ∀ (l : Replica) (k : tKey), k ∈ l.ac → k.bal ≠ 0 → k ∈ l.rc
  }

  -- An attempt proposes once: at ballot 0 on the slow path, above when its recovery ends.
  Lemma stages {
    invariant rc_stage :
      ∀ (l : Replica) (k : tKey) (a : tRc), l.rc[k]? = some a → 0 ≤ a.stage ∧ a.stage ≤ 3
    invariant ac_ended :
      ∀ (l : Replica) (k : tKey) (a : tRc), l.rc[k]? = some a → k ∈ l.ac → a.stage = 3
    invariant ended_ac :
      ∀ (l : Replica) (k : tKey) (a : tRc), l.rc[k]? = some a → a.stage = 3 → k ∈ l.ac
    invariant slow_started :
      ∀ (l : Replica) (i : tId) (a : tPa), l.pa[i]? = some a →
        ({ cid := i, bal := 0 } : tKey) ∈ l.ac → a.done = true ∧ a.fast = false
    invariant slow_known :
      ∀ (l : Replica) (i : tId) (a : tPa), l.pa[i]? = some a → a.done = true →
        a.fast = false → ({ cid := i, bal := 0 } : tKey) ∈ l.ac
    invariant fast_done :
      ∀ (l : Replica) (i : tId) (a : tPa), l.pa[i]? = some a → a.fast = true → a.done = true
  }

  -- A replica's records, and the payloads of messages.
  Lemma records {
    invariant rec_bal :
      ∀ (x : Replica) (i : tId) (rec : tRec), x.st[i]? = some rec →
        0 ≤ rec.abal ∧ rec.abal ≤ rec.bal
    invariant rec_abal :
      ∀ (x : Replica) (i : tId) (rec : tRec), x.st[i]? = some rec → rec.abal ≠ 0 →
        rec.phase ≠ tPhase.Initial ∧ rec.phase ≠ tPhase.PreAccepted
    invariant rec_seen :
      ∀ (x : Replica) (i : tId) (rec : tRec), x.st[i]? = some rec →
        rec.phase ≠ tPhase.Initial → rec.cmd ≠ 0
    invariant rec_pre :
      ∀ (x : Replica) (i : tId) (rec : tRec), x.st[i]? = some rec →
        rec.phase = tPhase.PreAccepted → rec.cmd = rec.initCmd ∧ rec.cmd ≠ 1
    invariant preaccept_cmd : ∀ e : ePreAccept, sent e s → e.cmd ≠ 0 ∧ e.cmd ≠ 1
    invariant accept_cmd : ∀ e : eAccept, sent e s → e.cmd ≠ 0
    invariant commit_cmd : ∀ e : eCommit, sent e s → e.cmd ≠ 0
    invariant validate_cmd : ∀ e : eValidate, sent e s → e.cmd ≠ 0 ∧ e.cmd ≠ 1
    invariant recok_cmd : ∀ e : eRecoverOK, sent e s → e.phase ≠ tPhase.Initial → e.cmd ≠ 0
    invariant recok_pre :
      ∀ e : eRecoverOK, sent e s → e.phase = tPhase.PreAccepted → e.cmd ≠ 1
    invariant recok_abal : ∀ e : eRecoverOK, sent e s → 0 ≤ e.abal ∧ e.abal < e.ballot
    invariant recok_top :
      ∀ e : eRecoverOK, sent e s → e.abal ≠ 0 →
        e.phase ≠ tPhase.Initial ∧ e.phase ≠ tPhase.PreAccepted
    invariant pa_cmd :
      ∀ (r : Replica) (i : tId) (a : tPa), r.pa[i]? = some a → a.cmd ≠ 0 ∧ a.cmd ≠ 1
    invariant ac_cmd : ∀ (r : Replica) (k : tKey) (a : tAc), r.ac[k]? = some a → a.cmd ≠ 0
    invariant rc_vcmd :
      ∀ (r : Replica) (k : tKey) (a : tRc), r.rc[k]? = some a →
        (a.com = true ∨ a.acc = true) → a.vcmd ≠ 0
    invariant rc_pcmd :
      ∀ (r : Replica) (k : tKey) (a : tRc), r.rc[k]? = some a → a.pany = true →
        a.pcmd ≠ 0 ∧ a.pcmd ≠ 1
    invariant rc_lcmd :
      ∀ (r : Replica) (k : tKey) (a : tRc), r.rc[k]? = some a → a.late = true →
        (a.lphase = tPhase.Committed ∨ a.lphase = tPhase.Accepted) → a.lcmd ≠ 0
    invariant rc_bmax0 : ∀ (r : Replica) (k : tKey) (a : tRc), r.rc[k]? = some a → 0 ≤ a.bmax
    invariant rc_validating_pany :
      ∀ (r : Replica) (k : tKey) (a : tRc), r.rc[k]? = some a →
        (a.stage = 1 ∨ a.stage = 2) → a.pany = true
  }

  -- A `PreAccept` has the payload and the dependencies its command's initial coordinator holds.
  Lemma preaccepts {
    invariant preaccept_rep : ∀ e : ePreAccept, sent e s → e.sender = (e.cid).rep
    invariant preaccept_sub :
      ∀ (e : ePreAccept) (l : Replica), sent e s → l.ref = (e.cid).rep → e.cid ∈ l.pa
    invariant preaccept_value :
      ∀ (e : ePreAccept) (l : Replica) (f : tPa), sent e s → l.pa[e.cid]? = some f → e.cmd = f.cmd
    invariant preaccept_deps :
      ∀ (e : ePreAccept) (l : Replica) (f : tPa), sent e s → l.pa[e.cid]? = some f →
        e.deps = f.deps
  }

  -- So has a `Validate`,
  Lemma validations {
    invariant validate_rep : ∀ e : eValidate, sent e s → (e.cid).rep ∈ replicas
    invariant validate_sub :
      ∀ (e : eValidate) (l : Replica), sent e s → l.ref = (e.cid).rep → e.cid ∈ l.pa
    invariant validate_value :
      ∀ (e : eValidate) (l : Replica) (f : tPa), sent e s → l.pa[e.cid]? = some f → e.cmd = f.cmd
    invariant validate_deps :
      ∀ (e : eValidate) (l : Replica) (f : tPa), sent e s → l.pa[e.cid]? = some f →
        e.deps = f.deps
  }

  -- a record's initial payload and dependencies,
  Lemma inits {
    invariant init_rep :
      ∀ (x : Replica) (i : tId) (rec : tRec), x.st[i]? = some rec → rec.initCmd ≠ 0 →
        i.rep ∈ replicas
    invariant init_sub :
      ∀ (x l : Replica) (i : tId) (rec : tRec), x.st[i]? = some rec → rec.initCmd ≠ 0 →
        l.ref = i.rep → i ∈ l.pa
    invariant init_value :
      ∀ (x l : Replica) (i : tId) (rec : tRec) (f : tPa), x.st[i]? = some rec → rec.initCmd ≠ 0 →
        l.pa[i]? = some f → rec.initCmd = f.cmd
    invariant init_deps :
      ∀ (x l : Replica) (i : tId) (rec : tRec) (f : tPa), x.st[i]? = some rec → rec.initCmd ≠ 0 →
        l.pa[i]? = some f → rec.initDep = f.deps
  }

  -- a reply that reports a pre-accepted record,
  Lemma prereplies {
    invariant recok_pre_rep :
      ∀ e : eRecoverOK, sent e s → e.phase = tPhase.PreAccepted → (e.cid).rep ∈ replicas
    invariant recok_pre_sub :
      ∀ (e : eRecoverOK) (l : Replica), sent e s → e.phase = tPhase.PreAccepted →
        l.ref = (e.cid).rep → e.cid ∈ l.pa
    invariant recok_pre_value :
      ∀ (e : eRecoverOK) (l : Replica) (f : tPa), sent e s → e.phase = tPhase.PreAccepted →
        l.pa[e.cid]? = some f → e.cmd = f.cmd
    invariant recok_pre_deps :
      ∀ (e : eRecoverOK) (l : Replica) (f : tPa), sent e s → e.phase = tPhase.PreAccepted →
        l.pa[e.cid]? = some f → e.initDep = f.deps
  }

  -- and the value a recovery may come to validate.
  Lemma candidates {
    invariant rc_cand_rep :
      ∀ (c : Replica) (k : tKey) (a : tRc), c.rc[k]? = some a → a.pany = true →
        k.cid.rep ∈ replicas
    invariant rc_cand_sub :
      ∀ (c l : Replica) (k : tKey) (a : tRc), c.rc[k]? = some a → a.pany = true →
        l.ref = k.cid.rep → k.cid ∈ l.pa
    invariant rc_cand :
      ∀ (c l : Replica) (k : tKey) (a : tRc) (f : tPa), c.rc[k]? = some a → a.pany = true →
        l.pa[k.cid]? = some f → a.pcmd = f.cmd
    invariant rc_cand_deps :
      ∀ (c l : Replica) (k : tKey) (a : tRc) (f : tPa), c.rc[k]? = some a → a.pany = true →
        l.pa[k.cid]? = some f → a.pdeps = f.deps
  }

  -- A payload other than `⊥` and `Nop` is the command's initial payload: in a record and in a
  -- proposal,
  Lemma values {
    invariant rec_csub :
      ∀ (x l : Replica) (i : tId) (rec : tRec), x.st[i]? = some rec → rec.cmd ≠ 0 →
        rec.cmd ≠ 1 → l.ref = i.rep → i ∈ l.pa
    invariant rec_cvalue :
      ∀ (x l : Replica) (i : tId) (rec : tRec) (f : tPa), x.st[i]? = some rec →
        l.pa[i]? = some f → rec.cmd ≠ 0 → rec.cmd ≠ 1 → rec.cmd = f.cmd
    invariant ac_csub :
      ∀ (c l : Replica) (k : tKey) (a : tAc), c.ac[k]? = some a → a.cmd ≠ 1 →
        l.ref = k.cid.rep → k.cid ∈ l.pa
    invariant ac_cvalue :
      ∀ (c l : Replica) (k : tKey) (a : tAc) (f : tPa), c.ac[k]? = some a →
        l.pa[k.cid]? = some f → a.cmd ≠ 1 → a.cmd = f.cmd
  }

  -- in a message,
  Lemma payloads {
    invariant accept_csub :
      ∀ (e : eAccept) (l : Replica), sent e s → e.cmd ≠ 1 → l.ref = (e.cid).rep → e.cid ∈ l.pa
    invariant accept_cvalue :
      ∀ (e : eAccept) (l : Replica) (f : tPa), sent e s → l.pa[e.cid]? = some f →
        e.cmd ≠ 1 → e.cmd = f.cmd
    invariant commit_csub :
      ∀ (e : eCommit) (l : Replica), sent e s → e.cmd ≠ 1 → l.ref = (e.cid).rep → e.cid ∈ l.pa
    invariant commit_cvalue :
      ∀ (e : eCommit) (l : Replica) (f : tPa), sent e s → l.pa[e.cid]? = some f →
        e.cmd ≠ 1 → e.cmd = f.cmd
    invariant recok_csub :
      ∀ (e : eRecoverOK) (l : Replica), sent e s → e.cmd ≠ 0 → e.cmd ≠ 1 →
        l.ref = (e.cid).rep → e.cid ∈ l.pa
    invariant recok_cvalue :
      ∀ (e : eRecoverOK) (l : Replica) (f : tPa), sent e s → l.pa[e.cid]? = some f →
        e.cmd ≠ 0 → e.cmd ≠ 1 → e.cmd = f.cmd
  }

  -- and in the replies a recovery keeps.
  Lemma kept {
    invariant rc_vsub :
      ∀ (c l : Replica) (k : tKey) (a : tRc), c.rc[k]? = some a →
        (a.com = true ∨ a.acc = true) → a.vcmd ≠ 1 → l.ref = k.cid.rep → k.cid ∈ l.pa
    invariant rc_vvalue :
      ∀ (c l : Replica) (k : tKey) (a : tRc) (f : tPa), c.rc[k]? = some a →
        l.pa[k.cid]? = some f → (a.com = true ∨ a.acc = true) → a.vcmd ≠ 1 → a.vcmd = f.cmd
    invariant rc_lsub :
      ∀ (c l : Replica) (k : tKey) (a : tRc), c.rc[k]? = some a → a.late = true →
        (a.lphase = tPhase.Committed ∨ a.lphase = tPhase.Accepted) → a.lcmd ≠ 1 →
        l.ref = k.cid.rep → k.cid ∈ l.pa
    invariant rc_lvalue :
      ∀ (c l : Replica) (k : tKey) (a : tRc) (f : tPa), c.rc[k]? = some a →
        l.pa[k.cid]? = some f → a.late = true →
        (a.lphase = tPhase.Committed ∨ a.lphase = tPhase.Accepted) → a.lcmd ≠ 1 →
        a.lcmd = f.cmd
  }

  -- What a `PreAcceptOK` says about its sender.
  Lemma voters {
    invariant preok_known :
      ∀ (e : ePreAcceptOK) (x : Replica), sent e s → e.sender = x.ref → e.cid ∈ x.st
    invariant preok_recorded :
      ∀ (e : ePreAcceptOK) (x : Replica) (rec : tRec), sent e s → e.sender = x.ref →
        x.st[e.cid]? = some rec → rec.phase ≠ tPhase.Initial ∧ rec.initCmd ≠ 0
    invariant preok_deps :
      ∀ (e : ePreAcceptOK) (x : Replica) (rec : tRec), sent e s → e.sender = x.ref →
        x.st[e.cid]? = some rec → rec.phase = tPhase.PreAccepted → rec.dep = e.deps
    invariant preok_unique :
      ∀ e1 e2 : ePreAcceptOK, sent e1 s → sent e2 s → e1.sender = e2.sender →
        e1.cid = e2.cid → e1.deps = e2.deps
  }

  -- Invariant 8 of the paper: of two conflicting commands a replica pre-accepted, one is
  -- among the dependencies it answered for the other. A reply has the initial dependencies.
  Lemma ordering {
    invariant preok_init :
      ∀ (e : ePreAcceptOK) (l : Replica) (f : tPa) (y : tId), sent e s →
        l.pa[e.cid]? = some f → y ∈ f.deps → y ∈ e.deps
    invariant preok_order :
      ∀ (e1 e2 : ePreAcceptOK) (l1 l2 : Replica) (f1 f2 : tPa), sent e1 s → sent e2 s →
        e1.sender = e2.sender → l1.pa[e1.cid]? = some f1 → l2.pa[e2.cid]? = some f2 →
        conflicts f1.cmd f2.cmd = true → e1.cid ≠ e2.cid → ¬ (e1.cid ∈ e2.deps) →
        e2.cid ∈ e1.deps
  }

  -- The message behind an entry of a coordinator's record, and behind a pre-accepted record.
  -- These are the invariants that conclude that a message exists; the solvers get them
  -- with no other premise.
  Lemma witnesses {
    invariant acks_replied :
      ∀ (l : Replica) (i : tId) (a : tPa) (x : PLean.MachineRef), l.pa[i]? = some a →
        x ∈ a.acks → ∃ e : ePreAcceptOK, sent e s ∧ e.sender = x ∧ e.cid = i
    invariant ac_replied :
      ∀ (l : Replica) (k : tKey) (a : tAc) (x : PLean.MachineRef), l.ac[k]? = some a →
        x ∈ a.acks →
        ∃ e : eAcceptOK, sent e s ∧ e.sender = x ∧ e.cid = k.cid ∧ e.ballot = k.bal
    invariant rc_replied :
      ∀ (l : Replica) (k : tKey) (a : tRc) (x : PLean.MachineRef), l.rc[k]? = some a →
        x ∈ a.acks →
        ∃ e : eRecoverOK, sent e s ∧ e.sender = x ∧ e.cid = k.cid ∧ e.ballot = k.bal
    invariant rc_lfrom :
      ∀ (l : Replica) (k : tKey) (a : tRc), l.rc[k]? = some a → a.late = true →
        ∃ e : eRecoverOK, sent e s ∧ e.sender = a.lfrom ∧ e.cid = k.cid ∧ e.ballot = k.bal
    invariant waits_sent :
      ∀ (r : Replica) (w : tWaiting), w ∈ r.waits →
        ∃ m : eWaiting, sent m s ∧ m.cid = w.cid ∧ m.ballot = w.ballot ∧ m.k = w.k
    invariant inv_from :
      ∀ (l : Replica) (k : tKey) (a : tRc) (y : tInv), l.rc[k]? = some a → y ∈ a.inv →
        ∃ e : eValidateOK, sent e s ∧ e.cid = k.cid ∧ e.ballot = k.bal ∧ y ∈ e.inv
    invariant pre_voted :
      ∀ (x : Replica) (i : tId) (rec : tRec), x.st[i]? = some rec →
        rec.phase = tPhase.PreAccepted →
        ∃ e : ePreAcceptOK, sent e s ∧ e.sender = x.ref ∧ e.cid = i
    invariant promise_pre :
      ∀ e : eRecoverOK, sent e s → e.phase = tPhase.PreAccepted →
        ∃ p : ePreAcceptOK, sent p s ∧ p.sender = e.sender ∧ p.cid = e.cid
  }

  -- The replies to a command's `PreAccept`s.
  Lemma phase1 {
    invariant pa_self :
      ∀ (l : Replica) (i : tId) (a : tPa), l.pa[i]? = some a → l.ref ∈ a.eqs
    invariant eqs_acks :
      ∀ (l : Replica) (i : tId) (a : tPa) (x : PLean.MachineRef), l.pa[i]? = some a →
        x ∈ a.eqs → x ∈ a.acks
    invariant acks_known :
      ∀ (l x : Replica) (i : tId) (a : tPa), l.pa[i]? = some a → x.ref ∈ a.acks → i ∈ x.st
    invariant acks_seen :
      ∀ (l x : Replica) (i : tId) (a : tPa) (rec : tRec), l.pa[i]? = some a →
        x.ref ∈ a.acks → x.st[i]? = some rec → rec.phase ≠ tPhase.Initial
    invariant eqs_same :
      ∀ (l : Replica) (i : tId) (a : tPa) (e : ePreAcceptOK), l.pa[i]? = some a → sent e s →
        e.sender ∈ a.eqs → e.cid = i → e.deps = a.deps
    invariant udeps_sup :
      ∀ (l : Replica) (i : tId) (a : tPa) (e : ePreAcceptOK) (y : tId), l.pa[i]? = some a →
        sent e s → e.sender ∈ a.acks → e.cid = i → y ∈ e.deps → y ∈ a.udeps
    invariant pa_fast :
      ∀ (l : Replica) (i : tId) (a : tPa), l.pa[i]? = some a → a.fast = true →
        (a.eqs.card : Int) ≥ fsize
    invariant pa_done :
      ∀ (l : Replica) (i : tId) (a : tPa), l.pa[i]? = some a → a.done = true →
        (a.acks.card : Int) ≥ qsize
    invariant slow_value :
      ∀ (l : Replica) (i : tId) (a : tPa) (c : tAc), l.pa[i]? = some a →
        l.ac[({ cid := i, bal := 0 } : tKey)]? = some c → c.cmd = a.cmd
    invariant slow_deps :
      ∀ (l : Replica) (i : tId) (a : tPa) (c : tAc), l.pa[i]? = some a →
        l.ac[({ cid := i, bal := 0 } : tKey)]? = some c → c.deps = a.udeps
  }

  -- An `Accept` is of what the coordinator of its ballot proposed; a vote is recorded by its
  -- sender; a coordinator knows the command of its own attempts.
  Lemma votes {
    invariant accept_ballot : ∀ e : eAccept, sent e s → e.ballot ≥ 0
    invariant accept_leader : ∀ e : eAccept, sent e s → e.sender = leader e.cid e.ballot
    invariant accept_sender :
      ∀ (e : eAccept) (l : Replica), sent e s → e.sender = l.ref →
        ({ cid := e.cid, bal := e.ballot } : tKey) ∈ l.ac
    invariant accept_value :
      ∀ (e : eAccept) (l : Replica) (a : tAc), sent e s →
        l.ac[({ cid := e.cid, bal := e.ballot } : tKey)]? = some a → a.cmd = e.cmd
    invariant accept_deps :
      ∀ (e : eAccept) (l : Replica) (a : tAc), sent e s →
        l.ac[({ cid := e.cid, bal := e.ballot } : tKey)]? = some a → a.deps = e.deps
    invariant vote_known :
      ∀ (e : eAcceptOK) (x : Replica), sent e s → e.sender = x.ref → e.cid ∈ x.st
    invariant vote_recorded :
      ∀ (e : eAcceptOK) (x : Replica) (rec : tRec), sent e s → e.sender = x.ref →
        x.st[e.cid]? = some rec →
        e.ballot ≤ rec.abal ∧ rec.phase ≠ tPhase.Initial ∧ rec.phase ≠ tPhase.PreAccepted
    invariant own_started : ∀ (l : Replica) (k : tKey), k ∈ l.rc → k.cid ∈ l.st
    invariant own_known : ∀ (l : Replica) (k : tKey), k ∈ l.ac → k.cid ∈ l.st
    invariant own_promised :
      ∀ (l : Replica) (k : tKey) (rec : tRec), k ∈ l.rc → l.st[k.cid]? = some rec →
        k.bal ≤ rec.bal
    invariant own_vote :
      ∀ (l : Replica) (k : tKey) (rec : tRec), k ∈ l.ac → l.st[k.cid]? = some rec →
        rec.bal = k.bal →
        rec.abal = k.bal ∧ rec.phase ≠ tPhase.Initial ∧ rec.phase ≠ tPhase.PreAccepted
  }

  -- An accepted record, and a reply that reports one, is of what the coordinator of its
  -- ballot proposed. (Apart from `votes`: with a record leading to its coordinator, and a
  -- message to its sender's record, the solvers' instantiation does not end.)
  Lemma accepted {
    invariant accepted_leader :
      ∀ (x : Replica) (i : tId) (rec : tRec), x.st[i]? = some rec →
        rec.phase = tPhase.Accepted → leader i rec.abal ∈ replicas
    invariant accepted_proposed :
      ∀ (x l : Replica) (i : tId) (rec : tRec), x.st[i]? = some rec →
        rec.phase = tPhase.Accepted → l.ref = leader i rec.abal →
        ({ cid := i, bal := rec.abal } : tKey) ∈ l.ac
    invariant accepted_value :
      ∀ (x l : Replica) (i : tId) (rec : tRec) (a : tAc), x.st[i]? = some rec →
        rec.phase = tPhase.Accepted → l.ac[({ cid := i, bal := rec.abal } : tKey)]? = some a →
        a.cmd = rec.cmd
    invariant accepted_deps :
      ∀ (x l : Replica) (i : tId) (rec : tRec) (a : tAc), x.st[i]? = some rec →
        rec.phase = tPhase.Accepted → l.ac[({ cid := i, bal := rec.abal } : tKey)]? = some a →
        a.deps = rec.dep
    invariant reply_accepted_leader :
      ∀ e : eRecoverOK, sent e s → e.phase = tPhase.Accepted →
        leader e.cid e.abal ∈ replicas
    invariant reply_accepted_proposed :
      ∀ (e : eRecoverOK) (l : Replica), sent e s → e.phase = tPhase.Accepted →
        l.ref = leader e.cid e.abal → ({ cid := e.cid, bal := e.abal } : tKey) ∈ l.ac
    invariant reply_accepted_value :
      ∀ (e : eRecoverOK) (l : Replica) (a : tAc), sent e s → e.phase = tPhase.Accepted →
        l.ac[({ cid := e.cid, bal := e.abal } : tKey)]? = some a → a.cmd = e.cmd
    invariant reply_accepted_deps :
      ∀ (e : eRecoverOK) (l : Replica) (a : tAc), sent e s → e.phase = tPhase.Accepted →
        l.ac[({ cid := e.cid, bal := e.abal } : tKey)]? = some a → a.deps = e.dep
  }

  -- What a `RecoverOK` says about its sender.
  Lemma promises {
    invariant promise_known :
      ∀ (e : eRecoverOK) (x : Replica), sent e s → e.sender = x.ref → e.cid ∈ x.st
    invariant promise_recorded :
      ∀ (e : eRecoverOK) (x : Replica) (rec : tRec), sent e s → e.sender = x.ref →
        x.st[e.cid]? = some rec → e.ballot ≤ rec.bal
    invariant promise_unique :
      ∀ e1 e2 : eRecoverOK, sent e1 s → sent e2 s → e1.sender = e2.sender → e1.cid = e2.cid →
        e1.ballot = e2.ballot → e1.abal = e2.abal ∧ e1.phase = e2.phase ∧ e1.cmd = e2.cmd
    invariant promise_unique_dep :
      ∀ e1 e2 : eRecoverOK, sent e1 s → sent e2 s → e1.sender = e2.sender → e1.cid = e2.cid →
        e1.ballot = e2.ballot → e1.dep = e2.dep
    invariant promise_unique_init :
      ∀ e1 e2 : eRecoverOK, sent e1 s → sent e2 s → e1.sender = e2.sender → e1.cid = e2.cid →
        e1.ballot = e2.ballot → e1.initDep = e2.initDep
    invariant promise_voted :
      ∀ (e : eRecoverOK) (p : ePreAcceptOK), sent e s → sent p s → e.sender = p.sender →
        e.cid = p.cid → e.phase ≠ tPhase.Initial
    invariant promise_voted_deps :
      ∀ (e : eRecoverOK) (p : ePreAcceptOK), sent e s → sent p s → e.sender = p.sender →
        e.cid = p.cid → e.phase = tPhase.PreAccepted → e.dep = p.deps
    invariant vote_gap :
      ∀ (e1 : eRecoverOK) (e2 : eAcceptOK), sent e1 s → sent e2 s → e1.sender = e2.sender →
        e1.cid = e2.cid → e2.ballot < e1.ballot →
        e2.ballot ≤ e1.abal ∧ e1.phase ≠ tPhase.Initial ∧ e1.phase ≠ tPhase.PreAccepted
  }

  -- A replica whose reply a recovery counted, or kept as the late one, has joined the
  -- recovery's ballot: it sends no other reply to it.
  Lemma repliers {
    invariant rc_acks_known :
      ∀ (l x : Replica) (k : tKey) (a : tRc), l.rc[k]? = some a → x.ref ∈ a.acks → k.cid ∈ x.st
    invariant rc_acks_promised :
      ∀ (l x : Replica) (k : tKey) (a : tRc) (rec : tRec), l.rc[k]? = some a → x.ref ∈ a.acks →
        x.st[k.cid]? = some rec → k.bal ≤ rec.bal
    invariant rc_late_known :
      ∀ (l x : Replica) (k : tKey) (a : tRc), l.rc[k]? = some a → a.late = true →
        x.ref = a.lfrom → k.cid ∈ x.st
    invariant rc_late_promised :
      ∀ (l x : Replica) (k : tKey) (a : tRc) (rec : tRec), l.rc[k]? = some a → a.late = true →
        x.ref = a.lfrom → x.st[k.cid]? = some rec → k.bal ≤ rec.bal
  }

  -- The replies to a recovery's `Recover`s.
  Lemma recovery {
    invariant rc_self :
      ∀ (l : Replica) (k : tKey) (a : tRc), l.rc[k]? = some a → l.ref ∈ a.acks
    invariant rc_bmax :
      ∀ (l : Replica) (k : tKey) (a : tRc) (e : eRecoverOK), l.rc[k]? = some a → sent e s →
        e.sender ∈ a.acks → e.cid = k.cid → e.ballot = k.bal → e.abal ≤ a.bmax
    invariant rc_flags :
      ∀ (l : Replica) (k : tKey) (a : tRc) (e : eRecoverOK), l.rc[k]? = some a → sent e s →
        e.sender ∈ a.acks → e.cid = k.cid → e.ballot = k.bal → e.abal = a.bmax →
        (e.phase = tPhase.Committed → a.com = true) ∧
        (e.phase = tPhase.Accepted → a.acc = true)
    invariant rc_top :
      ∀ (l : Replica) (k : tKey) (a : tRc), l.rc[k]? = some a → a.bmax ≠ 0 →
        a.com = false → a.acc = true
    invariant rc_vfrom :
      ∀ (l : Replica) (k : tKey) (a : tRc), l.rc[k]? = some a →
        (a.com = true ∨ a.acc = true) → a.vfrom ∈ a.acks
    invariant rc_v :
      ∀ (l : Replica) (k : tKey) (a : tRc) (e : eRecoverOK), l.rc[k]? = some a →
        (a.com = true ∨ a.acc = true) → sent e s → e.sender = a.vfrom → e.cid = k.cid →
        e.ballot = k.bal → e.abal = a.bmax ∧ e.cmd = a.vcmd ∧
        (a.com = true → e.phase = tPhase.Committed) ∧ (a.com = false → e.phase = tPhase.Accepted)
    invariant rc_v_deps :
      ∀ (l : Replica) (k : tKey) (a : tRc) (e : eRecoverOK), l.rc[k]? = some a →
        (a.com = true ∨ a.acc = true) → sent e s → e.sender = a.vfrom → e.cid = k.cid →
        e.ballot = k.bal → e.dep = a.vdeps
    invariant rc_lead :
      ∀ (l : Replica) (k : tKey) (a : tRc), l.rc[k]? = some a → a.lead = true →
        k.cid.rep ∈ a.acks
    invariant rc_led :
      ∀ (l : Replica) (k : tKey) (a : tRc), l.rc[k]? = some a → k.cid.rep ∈ a.acks →
        a.lead = true
    invariant rc_pre_acks :
      ∀ (l : Replica) (k : tKey) (a : tRc) (x : PLean.MachineRef), l.rc[k]? = some a →
        x ∈ a.pre → x ∈ a.acks
    invariant rc_pany :
      ∀ (l : Replica) (k : tKey) (a : tRc) (x : PLean.MachineRef), l.rc[k]? = some a →
        x ∈ a.pre → a.pany = true
    invariant rc_pre :
      ∀ (l : Replica) (k : tKey) (a : tRc) (e : eRecoverOK), l.rc[k]? = some a → sent e s →
        e.sender ∈ a.pre → e.cid = k.cid → e.ballot = k.bal → e.phase = tPhase.PreAccepted
    invariant rc_pre_deps :
      ∀ (l : Replica) (k : tKey) (a : tRc) (e : eRecoverOK), l.rc[k]? = some a → sent e s →
        e.sender ∈ a.pre → e.cid = k.cid → e.ballot = k.bal → e.dep = e.initDep
    invariant rc_not_pre :
      ∀ (l : Replica) (k : tKey) (a : tRc) (e : eRecoverOK), l.rc[k]? = some a → sent e s →
        e.sender ∈ a.acks → ¬ (e.sender ∈ a.pre) → e.cid = k.cid → e.ballot = k.bal →
        ¬ (e.phase = tPhase.PreAccepted ∧ e.dep = e.initDep)
    invariant rc_l :
      ∀ (l : Replica) (k : tKey) (a : tRc) (e : eRecoverOK), l.rc[k]? = some a → a.late = true →
        sent e s → e.sender = a.lfrom → e.cid = k.cid → e.ballot = k.bal →
        e.phase = a.lphase ∧ e.cmd = a.lcmd
    invariant rc_l_deps :
      ∀ (l : Replica) (k : tKey) (a : tRc) (e : eRecoverOK), l.rc[k]? = some a → a.late = true →
        sent e s → e.sender = a.lfrom → e.cid = k.cid → e.ballot = k.bal → e.dep = a.ldeps
    invariant rc_llead :
      ∀ (l : Replica) (k : tKey) (a : tRc), l.rc[k]? = some a → a.late = true →
        a.lphase ≠ tPhase.Committed → a.lphase ≠ tPhase.Accepted → a.lfrom = k.cid.rep
  }

  -- A `Commit` is of what the coordinator of its ballot decided: what it proposed, once a quorum
  -- accepted it or a recovery found it committed, or the fast path's value.
  Lemma decisions {
    invariant commit_leader : ∀ e : eCommit, sent e s → leader e.cid e.ballot ∈ replicas
    invariant commit_slow :
      ∀ (e : eCommit) (l : Replica) (d : tAc), sent e s →
        l.ac[({ cid := e.cid, bal := e.ballot } : tKey)]? = some d → d.done = true ∧ d.cmd = e.cmd
    invariant commit_slow_deps :
      ∀ (e : eCommit) (l : Replica) (d : tAc), sent e s →
        l.ac[({ cid := e.cid, bal := e.ballot } : tKey)]? = some d → d.deps = e.deps
    invariant commit_fast_known :
      ∀ (e : eCommit) (l : Replica), sent e s → l.ref = leader e.cid e.ballot →
        ¬ (({ cid := e.cid, bal := e.ballot } : tKey) ∈ l.ac) → e.ballot = 0 ∧ e.cid ∈ l.pa
    invariant commit_fast :
      ∀ (e : eCommit) (l : Replica) (f : tPa), sent e s →
        ¬ (({ cid := e.cid, bal := e.ballot } : tKey) ∈ l.ac) → e.ballot = 0 →
        l.pa[e.cid]? = some f → f.fast = true ∧ f.cmd = e.cmd
    invariant commit_fast_deps :
      ∀ (e : eCommit) (l : Replica) (f : tPa), sent e s →
        ¬ (({ cid := e.cid, bal := e.ballot } : tKey) ∈ l.ac) → e.ballot = 0 →
        l.pa[e.cid]? = some f → f.deps = e.deps
  }

  -- So is a committed record,
  Lemma committed {
    invariant committed_leader :
      ∀ (x : Replica) (i : tId) (rec : tRec), x.st[i]? = some rec →
        rec.phase = tPhase.Committed → leader i rec.abal ∈ replicas
    invariant committed_slow :
      ∀ (x l : Replica) (i : tId) (rec : tRec) (d : tAc), x.st[i]? = some rec →
        rec.phase = tPhase.Committed → l.ac[({ cid := i, bal := rec.abal } : tKey)]? = some d →
        d.done = true ∧ d.cmd = rec.cmd
    invariant committed_slow_deps :
      ∀ (x l : Replica) (i : tId) (rec : tRec) (d : tAc), x.st[i]? = some rec →
        rec.phase = tPhase.Committed → l.ac[({ cid := i, bal := rec.abal } : tKey)]? = some d →
        d.deps = rec.dep
    invariant committed_fast_known :
      ∀ (x l : Replica) (i : tId) (rec : tRec), x.st[i]? = some rec →
        rec.phase = tPhase.Committed → l.ref = leader i rec.abal →
        ¬ (({ cid := i, bal := rec.abal } : tKey) ∈ l.ac) → rec.abal = 0 ∧ i ∈ l.pa
    invariant committed_fast :
      ∀ (x l : Replica) (i : tId) (rec : tRec) (f : tPa), x.st[i]? = some rec →
        rec.phase = tPhase.Committed → ¬ (({ cid := i, bal := rec.abal } : tKey) ∈ l.ac) →
        rec.abal = 0 → l.pa[i]? = some f → f.fast = true ∧ f.cmd = rec.cmd
    invariant committed_fast_deps :
      ∀ (x l : Replica) (i : tId) (rec : tRec) (f : tPa), x.st[i]? = some rec →
        rec.phase = tPhase.Committed → ¬ (({ cid := i, bal := rec.abal } : tKey) ∈ l.ac) →
        rec.abal = 0 → l.pa[i]? = some f → f.deps = rec.dep
  }

  -- and a reply that reports one.
  Lemma reported {
    invariant reply_committed_leader :
      ∀ e : eRecoverOK, sent e s → e.phase = tPhase.Committed →
        leader e.cid e.abal ∈ replicas
    invariant reply_committed_slow :
      ∀ (e : eRecoverOK) (l : Replica) (d : tAc), sent e s → e.phase = tPhase.Committed →
        l.ac[({ cid := e.cid, bal := e.abal } : tKey)]? = some d → d.done = true ∧ d.cmd = e.cmd
    invariant reply_committed_slow_deps :
      ∀ (e : eRecoverOK) (l : Replica) (d : tAc), sent e s → e.phase = tPhase.Committed →
        l.ac[({ cid := e.cid, bal := e.abal } : tKey)]? = some d → d.deps = e.dep
    invariant reply_committed_fast_known :
      ∀ (e : eRecoverOK) (l : Replica), sent e s → e.phase = tPhase.Committed →
        l.ref = leader e.cid e.abal → ¬ (({ cid := e.cid, bal := e.abal } : tKey) ∈ l.ac) →
        e.abal = 0 ∧ e.cid ∈ l.pa
    invariant reply_committed_fast :
      ∀ (e : eRecoverOK) (l : Replica) (f : tPa), sent e s → e.phase = tPhase.Committed →
        ¬ (({ cid := e.cid, bal := e.abal } : tKey) ∈ l.ac) → e.abal = 0 → l.pa[e.cid]? = some f →
        f.fast = true ∧ f.cmd = e.cmd
    invariant reply_committed_fast_deps :
      ∀ (e : eRecoverOK) (l : Replica) (f : tPa), sent e s → e.phase = tPhase.Committed →
        ¬ (({ cid := e.cid, bal := e.abal } : tKey) ∈ l.ac) → e.abal = 0 → l.pa[e.cid]? = some f →
        f.deps = e.dep
  }

  -- A recovery that passed line 50 heard from a quorum, one past line 57 found what that
  -- line asks for, and a decided proposal was accepted by a quorum unless it was copied from
  -- a committed reply.
  Lemma evidence {
    invariant rc_quorum :
      ∀ (l : Replica) (k : tKey) (a : tRc), l.rc[k]? = some a → a.stage ≠ 0 →
        (a.acks.card : Int) ≥ qsize
    invariant rc_validating :
      ∀ (l : Replica) (k : tKey) (a : tRc), l.rc[k]? = some a → (a.stage = 1 ∨ a.stage = 2) →
        a.com = false ∧ a.acc = false ∧ a.lead = false ∧ a.pany = true ∧
        (a.pre.card : Int) ≥ (a.acks.card : Int) - fastFail
    invariant out_range :
      ∀ (l : Replica) (k : tKey) (a : tRc), l.rc[k]? = some a → a.stage = 3 →
        a.out = 54 ∨ a.out = 55 ∨ a.out = 56 ∨ a.out = 64 ∨ a.out = 65 ∨ a.out = 66 ∨
        a.out = 71 ∨ a.out = 73 ∨ a.out = 75 ∨ a.out = 77 ∨ a.out = 78 ∨ a.out = 79 ∨
        a.out = 80
    invariant out_val :
      ∀ (l : Replica) (k : tKey) (a : tRc), l.rc[k]? = some a → a.stage = 3 → a.out ≠ 54 →
        a.out ≠ 55 → a.out ≠ 56 → a.out ≠ 80 →
        a.com = false ∧ a.acc = false ∧ a.lead = false ∧ a.pany = true ∧
        (a.pre.card : Int) ≥ (a.acks.card : Int) - fastFail
    invariant done_slow :
      ∀ (l : Replica) (k : tKey) (c : tAc), l.ac[k]? = some c → c.done = true → k.bal = 0 →
        (c.acks.card : Int) ≥ qsize
    invariant done_quorum :
      ∀ (l : Replica) (k : tKey) (c : tAc) (a : tRc), l.ac[k]? = some c → c.done = true →
        l.rc[k]? = some a → a.out ≠ 54 → a.out ≠ 77 → (c.acks.card : Int) ≥ qsize
  }

  -- How a recovery ended: the line of Figure 5 (`out`) and what held at that line. Lines 54 to
  -- 56, and 80:
  Lemma outcomes {
    invariant out_54 :
      ∀ (l : Replica) (k : tKey) (a : tRc) (c : tAc), l.rc[k]? = some a → l.ac[k]? = some c →
        a.out = 54 → a.com = true ∧ c.done = true ∧ c.cmd = a.vcmd
    invariant out_54_deps :
      ∀ (l : Replica) (k : tKey) (a : tRc) (c : tAc), l.rc[k]? = some a → l.ac[k]? = some c →
        a.out = 54 → c.deps = a.vdeps
    invariant out_55 :
      ∀ (l : Replica) (k : tKey) (a : tRc) (c : tAc), l.rc[k]? = some a → l.ac[k]? = some c →
        a.out = 55 → a.com = false ∧ a.acc = true ∧ c.cmd = a.vcmd
    invariant out_55_deps :
      ∀ (l : Replica) (k : tKey) (a : tRc) (c : tAc), l.rc[k]? = some a → l.ac[k]? = some c →
        a.out = 55 → c.deps = a.vdeps
    invariant out_56 :
      ∀ (l : Replica) (k : tKey) (a : tRc) (c : tAc), l.rc[k]? = some a → l.ac[k]? = some c →
        a.out = 56 → a.com = false ∧ a.acc = false ∧ a.lead = true ∧ c.cmd = 1
    invariant out_80 :
      ∀ (l : Replica) (k : tKey) (a : tRc) (c : tAc), l.rc[k]? = some a → l.ac[k]? = some c →
        a.out = 80 →
        a.com = false ∧ a.acc = false ∧ a.lead = false ∧ c.cmd = 1 ∧
        ¬ (a.pany = true ∧ (a.pre.card : Int) ≥ (a.acks.card : Int) - fastFail)
  }

  -- after the validation, lines 64 to 75:
  Lemma validated {
    invariant out_64 :
      ∀ (l : Replica) (k : tKey) (a : tRc) (c : tAc), l.rc[k]? = some a → l.ac[k]? = some c →
        (a.out = 64 ∨ a.out = 73) → c.cmd = a.pcmd
    invariant out_64_deps :
      ∀ (l : Replica) (k : tKey) (a : tRc) (c : tAc), l.rc[k]? = some a → l.ac[k]? = some c →
        (a.out = 64 ∨ a.out = 73) → c.deps = a.pdeps
    invariant out_65 :
      ∀ (l : Replica) (k : tKey) (a : tRc) (c : tAc), l.rc[k]? = some a → l.ac[k]? = some c →
        a.out = 65 → anyCom a.inv = true ∧ c.cmd = 1
    invariant out_66 :
      ∀ (l : Replica) (k : tKey) (a : tRc) (c : tAc), l.rc[k]? = some a → l.ac[k]? = some c →
        a.out = 66 →
        (a.pre.card : Int) = (a.acks.card : Int) - fastFail ∧ anyOut a.inv a.acks = true ∧
        c.cmd = 1
    invariant out_71 :
      ∀ (l : Replica) (k : tKey) (a : tRc) (c : tAc), l.rc[k]? = some a → l.ac[k]? = some c →
        a.out = 71 → a.wit ∈ a.inv ∧ c.cmd = 1
    invariant out_75 :
      ∀ (l : Replica) (k : tKey) (a : tRc) (c : tAc), l.rc[k]? = some a → l.ac[k]? = some c →
        a.out = 75 → a.wit ∈ a.inv ∧ a.wwit ∈ l.waits ∧ a.wwit.cid = a.wit.cid ∧ c.cmd = 1
  }

  -- and on a late reply, lines 77 to 79.
  Lemma belated {
    invariant out_77 :
      ∀ (l : Replica) (k : tKey) (a : tRc) (c : tAc), l.rc[k]? = some a → l.ac[k]? = some c →
        a.out = 77 → a.late = true ∧ a.lphase = tPhase.Committed ∧ c.done = true ∧ c.cmd = a.lcmd
    invariant out_77_deps :
      ∀ (l : Replica) (k : tKey) (a : tRc) (c : tAc), l.rc[k]? = some a → l.ac[k]? = some c →
        a.out = 77 → c.deps = a.ldeps
    invariant out_78 :
      ∀ (l : Replica) (k : tKey) (a : tRc) (c : tAc), l.rc[k]? = some a → l.ac[k]? = some c →
        a.out = 78 → a.late = true ∧ a.lphase = tPhase.Accepted ∧ c.cmd = a.lcmd
    invariant out_78_deps :
      ∀ (l : Replica) (k : tKey) (a : tRc) (c : tAc), l.rc[k]? = some a → l.ac[k]? = some c →
        a.out = 78 → c.deps = a.ldeps
    invariant out_79 :
      ∀ (l : Replica) (k : tKey) (a : tRc) (c : tAc), l.rc[k]? = some a → l.ac[k]? = some c →
        a.out = 79 →
        a.late = true ∧ a.lphase ≠ tPhase.Committed ∧ a.lphase ≠ tPhase.Accepted ∧ c.cmd = 1
  }

  -- Line 71: the witness's command was committed with another payload than `Nop`, and
  -- without this command among its dependencies.
  Lemma invalidated {
    invariant out_71_leader :
      ∀ (l : Replica) (k : tKey) (a : tRc), l.rc[k]? = some a → a.out = 71 →
        leader a.wit.cid a.wbal ∈ replicas
    invariant out_71_slow :
      ∀ (l c : Replica) (k : tKey) (a : tRc) (d : tAc), l.rc[k]? = some a → a.out = 71 →
        c.ac[({ cid := a.wit.cid, bal := a.wbal } : tKey)]? = some d →
        d.done = true ∧ d.cmd ≠ 1
    invariant out_71_slow_deps :
      ∀ (l c : Replica) (k : tKey) (a : tRc) (d : tAc), l.rc[k]? = some a → a.out = 71 →
        c.ac[({ cid := a.wit.cid, bal := a.wbal } : tKey)]? = some d → ¬ (k.cid ∈ d.deps)
    invariant out_71_fast_known :
      ∀ (l c : Replica) (k : tKey) (a : tRc), l.rc[k]? = some a → a.out = 71 →
        c.ref = leader a.wit.cid a.wbal →
        ¬ (({ cid := a.wit.cid, bal := a.wbal } : tKey) ∈ c.ac) →
        a.wbal = 0 ∧ a.wit.cid ∈ c.pa
    invariant out_71_fast :
      ∀ (l c : Replica) (k : tKey) (a : tRc) (f : tPa), l.rc[k]? = some a → a.out = 71 →
        ¬ (({ cid := a.wit.cid, bal := a.wbal } : tKey) ∈ c.ac) → a.wbal = 0 →
        c.pa[a.wit.cid]? = some f → f.fast = true
    invariant out_71_fast_deps :
      ∀ (l c : Replica) (k : tKey) (a : tRc) (f : tPa), l.rc[k]? = some a → a.out = 71 →
        ¬ (({ cid := a.wit.cid, bal := a.wbal } : tKey) ∈ c.ac) → a.wbal = 0 →
        c.pa[a.wit.cid]? = some f → ¬ (k.cid ∈ f.deps)
  }

  -- A `Waiting` comes from a recovery that passed line 57.
  Lemma waiting {
    invariant waiting_leader :
      ∀ w : eWaiting, sent w s → leader w.cid w.ballot ∈ replicas
    invariant waiting_started :
      ∀ (w : eWaiting) (l : Replica), sent w s → l.ref = leader w.cid w.ballot →
        ({ cid := w.cid, bal := w.ballot } : tKey) ∈ l.rc
    invariant waiting_validated :
      ∀ (w : eWaiting) (l : Replica) (a : tRc), sent w s →
        l.rc[({ cid := w.cid, bal := w.ballot } : tKey)]? = some a →
        a.com = false ∧ a.acc = false ∧ a.lead = false ∧ a.pany = true ∧
        (a.pre.card : Int) ≥ (a.acks.card : Int) - fastFail ∧ (a.acks.card : Int) ≥ qsize ∧
        (a.pre.card : Int) = w.k
    invariant waiting_stage :
      ∀ (w : eWaiting) (l : Replica) (a : tRc), sent w s →
        l.rc[({ cid := w.cid, bal := w.ballot } : tKey)]? = some a → a.stage ≠ 0
    invariant waits_large :
      ∀ (r : Replica) (w : tWaiting), w ∈ r.waits →
        w.k > (replicas.card : Int) - maxFail - fastFail
  }

  -- The entries of a `ValidateOK`: commands outside the validated dependencies whose payload
  -- conflicts with the validated one, and that do not depend on the command.
  Lemma entries {
    invariant validateok_sub :
      ∀ (e : eValidateOK) (l : Replica), sent e s → l.ref = (e.cid).rep → e.cid ∈ l.pa
    invariant entry_ne : ∀ (e : eValidateOK) (y : tInv), sent e s → y ∈ e.inv → y.cid ≠ e.cid
    invariant entry_out :
      ∀ (e : eValidateOK) (y : tInv) (l0 : Replica) (f0 : tPa), sent e s → y ∈ e.inv →
        l0.pa[e.cid]? = some f0 → ¬ (y.cid ∈ f0.deps)
    invariant entry_rep :
      ∀ (e : eValidateOK) (y : tInv), sent e s → y ∈ e.inv → y.com = false →
        y.cid.rep ∈ replicas
    invariant entry_sub :
      ∀ (e : eValidateOK) (y : tInv) (lx : Replica), sent e s → y ∈ e.inv → y.com = false →
        lx.ref = y.cid.rep → y.cid ∈ lx.pa
    invariant entry_rival :
      ∀ (e : eValidateOK) (y : tInv) (lx l0 : Replica) (fx f0 : tPa), sent e s → y ∈ e.inv →
        y.com = false → lx.pa[y.cid]? = some fx → l0.pa[e.cid]? = some f0 →
        conflicts f0.cmd fx.cmd = true
    invariant entry_rival_deps :
      ∀ (e : eValidateOK) (y : tInv) (lx : Replica) (fx : tPa), sent e s → y ∈ e.inv →
        y.com = false → lx.pa[y.cid]? = some fx → ¬ (e.cid ∈ fx.deps)
  }

  -- An entry for a committed command: what it was committed with.
  Lemma com_entries {
    invariant entry_com_leader :
      ∀ (e : eValidateOK) (y : tInv), sent e s → y ∈ e.inv → y.com = true →
        leader y.cid y.bal ∈ replicas
    invariant entry_com_slow :
      ∀ (e : eValidateOK) (y : tInv) (ly : Replica) (d : tAc), sent e s → y ∈ e.inv →
        y.com = true → ly.ac[({ cid := y.cid, bal := y.bal } : tKey)]? = some d →
        d.done = true ∧ d.cmd ≠ 1
    invariant entry_com_slow_deps :
      ∀ (e : eValidateOK) (y : tInv) (ly : Replica) (d : tAc), sent e s → y ∈ e.inv →
        y.com = true → ly.ac[({ cid := y.cid, bal := y.bal } : tKey)]? = some d →
        ¬ (e.cid ∈ d.deps)
    invariant entry_com_conf :
      ∀ (e : eValidateOK) (y : tInv) (ly l0 : Replica) (d : tAc) (f0 : tPa), sent e s →
        y ∈ e.inv → y.com = true → ly.ac[({ cid := y.cid, bal := y.bal } : tKey)]? = some d →
        l0.pa[e.cid]? = some f0 → conflicts f0.cmd d.cmd = true
    invariant entry_com_fast_known :
      ∀ (e : eValidateOK) (y : tInv) (ly : Replica), sent e s → y ∈ e.inv → y.com = true →
        ly.ref = leader y.cid y.bal → ¬ (({ cid := y.cid, bal := y.bal } : tKey) ∈ ly.ac) →
        y.bal = 0 ∧ y.cid ∈ ly.pa
    invariant entry_com_fast :
      ∀ (e : eValidateOK) (y : tInv) (ly : Replica) (fx : tPa), sent e s → y ∈ e.inv →
        y.com = true → ¬ (({ cid := y.cid, bal := y.bal } : tKey) ∈ ly.ac) → y.bal = 0 →
        ly.pa[y.cid]? = some fx → fx.fast = true
    invariant entry_com_fast_deps :
      ∀ (e : eValidateOK) (y : tInv) (ly : Replica) (fx : tPa), sent e s → y ∈ e.inv →
        y.com = true → ¬ (({ cid := y.cid, bal := y.bal } : tKey) ∈ ly.ac) → y.bal = 0 →
        ly.pa[y.cid]? = some fx → ¬ (e.cid ∈ fx.deps)
    invariant entry_com_fconf :
      ∀ (e : eValidateOK) (y : tInv) (ly l0 : Replica) (fx f0 : tPa), sent e s → y ∈ e.inv →
        y.com = true → ¬ (({ cid := y.cid, bal := y.bal } : tKey) ∈ ly.ac) → y.bal = 0 →
        ly.pa[y.cid]? = some fx → l0.pa[e.cid]? = some f0 → conflicts f0.cmd fx.cmd = true
  }

  -- Once the initial coordinator took the fast path, it answers a `Recover` with an
  -- accepted or committed record.
  Lemma fastpath {
    invariant fast_own_known :
      ∀ (l : Replica) (i : tId) (f : tPa), l.pa[i]? = some f → f.fast = true → i ∈ l.st
    invariant fast_own :
      ∀ (l : Replica) (i : tId) (f : tPa) (rec : tRec), l.pa[i]? = some f → f.fast = true →
        l.st[i]? = some rec → rec.phase ≠ tPhase.Initial ∧ rec.phase ≠ tPhase.PreAccepted
    invariant fast_reply :
      ∀ (e : eRecoverOK) (l : Replica) (f : tPa), sent e s → e.sender = l.ref →
        l.pa[e.cid]? = some f → f.fast = true →
        e.phase ≠ tPhase.Initial ∧ e.phase ≠ tPhase.PreAccepted
  }

  Theorem safety {
    -- Invariant 9 of the paper: a decided value is the one every later ballot proposes.
    invariant decided_proposed :
      ∀ (l1 l2 : Replica) (k1 k2 : tKey) (a1 a2 : tAc), l1.ac[k1]? = some a1 →
        a1.done = true → l2.ac[k2]? = some a2 → k1.cid = k2.cid → k1.bal < k2.bal →
        a1.cmd = a2.cmd ∧ a1.deps = a2.deps
    -- Invariant 10: so is the value of the fast path.
    invariant fast_proposed :
      ∀ (l1 l2 : Replica) (i : tId) (k2 : tKey) (f : tPa) (a2 : tAc), l1.pa[i]? = some f →
        f.fast = true → l2.ac[k2]? = some a2 → k2.cid = i →
        f.cmd = a2.cmd ∧ f.deps = a2.deps
    -- Invariant 1 (Agreement): a command is committed with one payload and one set of
    -- dependencies.
    invariant agreement :
      ∀ (p q : Replica) (i : tId) (r1 r2 : tRec), p.st[i]? = some r1 → q.st[i]? = some r2 →
        r1.phase = tPhase.Committed → r2.phase = tPhase.Committed →
        r1.cmd = r2.cmd ∧ r1.dep = r2.dep
  }

  -- An `AcceptOK` answers a proposal of the coordinator of its ballot.
  Lemma vacc {
    invariant acceptok_leader : ∀ e : eAcceptOK, sent e s → leader e.cid e.ballot ∈ replicas
    invariant acceptok_proposed :
      ∀ (e : eAcceptOK) (l : Replica), sent e s → l.ref = leader e.cid e.ballot →
        ({ cid := e.cid, bal := e.ballot } : tKey) ∈ l.ac
  }

  -- A replica that answered a `Validate` keeps a payload and an initial payload for the
  -- command, at a ballot above 0.
  Lemma vval {
    invariant validate_ballot : ∀ e : eValidate, sent e s → e.ballot ≥ 1
    invariant validated_known :
      ∀ (w : eValidateOK) (x : Replica), sent w s → w.sender = x.ref → w.cid ∈ x.st
    invariant validated_rec :
      ∀ (w : eValidateOK) (x : Replica) (rec : tRec), sent w s → w.sender = x.ref →
        x.st[w.cid]? = some rec → rec.initCmd ≠ 0 ∧ rec.cmd ≠ 0 ∧ rec.bal ≥ 1
  }

  -- The `ValidateOK`s a recovery counted: from its quorum, all of it once it proposes at line
  -- 64 or 73; and none had an entry at line 64.
  Lemma vrc {
    invariant rc_vacks :
      ∀ (l : Replica) (k : tKey) (a : tRc) (x : PLean.MachineRef), l.rc[k]? = some a →
        x ∈ a.vacks → x ∈ a.acks
    invariant rc_vquorum :
      ∀ (l : Replica) (k : tKey) (a : tRc), l.rc[k]? = some a →
        (a.stage = 2 ∨ (a.stage = 3 ∧ (a.out = 64 ∨ a.out = 73))) →
        (a.vacks.card : Int) ≥ (a.acks.card : Int)
    invariant out_64_none :
      ∀ (l : Replica) (k : tKey) (a : tRc) (y : tInv), l.rc[k]? = some a → a.stage = 3 →
        a.out = 64 → ¬ (y ∈ a.inv)
  }

  -- The `ValidateOK` behind a replica a recovery counted, whose entries it kept.
  Lemma vwitness {
    invariant vacks_replied :
      ∀ (l : Replica) (k : tKey) (a : tRc) (x : PLean.MachineRef), l.rc[k]? = some a →
        x ∈ a.vacks →
        ∃ v : eValidateOK, sent v s ∧ v.sender = x ∧ v.cid = k.cid ∧ v.ballot = k.bal ∧
          (∀ y : tInv, y ∈ v.inv → y ∈ a.inv)
  }

  -- Line 73: the command of each entry was decided with `Nop` or with dependencies that have
  -- the recovered command, unless its initial dependencies have it. A decision is named by an
  -- `AcceptOK` of its ballot: the proposal there was decided with that value.
  Lemma vdecided {
    invariant out_73_decided :
      ∀ (l : Replica) (k : tKey) (a : tRc) (y : tInv) (lj : Replica) (fj : tPa),
        l.rc[k]? = some a → a.stage = 3 → a.out = 73 → y ∈ a.inv → lj.pa[y.cid]? = some fj →
        ¬ (k.cid ∈ fj.deps) →
        ∃ e : eAcceptOK, sent e s ∧ e.cid = y.cid ∧
          (∀ (ld : Replica) (d : tAc),
            ld.ac[({ cid := y.cid, bal := e.ballot } : tKey)]? = some d →
            d.done = true ∧ (d.cmd = 1 ∨ k.cid ∈ d.deps))
  }

  -- What line 86 tells of two commands a replica pre-accepted or validated, whose initial
  -- payloads conflict: the one it pre-accepted or validated second depends on the other, or
  -- has the other in `I`, or the other was decided with `Nop` or depends on it.
  Lemma vorder {
    invariant validated_preok :
      ∀ (v : eValidateOK) (p : ePreAcceptOK) (li lj : Replica) (fi fj : tPa), sent v s →
        sent p s → v.sender = p.sender → v.cid ≠ p.cid → li.pa[v.cid]? = some fi →
        lj.pa[p.cid]? = some fj → conflicts fi.cmd fj.cmd = true →
        ¬ (v.cid ∈ p.deps) → ¬ (p.cid ∈ fi.deps) → invHas v.inv p.cid = false →
        ∃ e : eAcceptOK, sent e s ∧ e.cid = p.cid ∧
          (∀ (ld : Replica) (d : tAc),
            ld.ac[({ cid := p.cid, bal := e.ballot } : tKey)]? = some d →
            d.done = true ∧ (d.cmd = 1 ∨ v.cid ∈ d.deps))
    invariant validated_pair :
      ∀ (v w : eValidateOK) (li lj : Replica) (fi fj : tPa), sent v s → sent w s →
        v.sender = w.sender → v.cid ≠ w.cid → li.pa[v.cid]? = some fi →
        lj.pa[w.cid]? = some fj → conflicts fi.cmd fj.cmd = true →
        ¬ (w.cid ∈ fi.deps) → ¬ (v.cid ∈ fj.deps) →
        invHas v.inv w.cid = false → invHas w.inv v.cid = false →
        ∃ e : eAcceptOK, sent e s ∧
          ((e.cid = w.cid ∧
            (∀ (ld : Replica) (d : tAc),
              ld.ac[({ cid := w.cid, bal := e.ballot } : tKey)]? = some d →
              d.done = true ∧ (d.cmd = 1 ∨ v.cid ∈ d.deps))) ∨
           (e.cid = v.cid ∧
            (∀ (ld : Replica) (d : tAc),
              ld.ac[({ cid := v.cid, bal := e.ballot } : tKey)]? = some d →
              d.done = true ∧ (d.cmd = 1 ∨ w.cid ∈ d.deps))))
  }

  Theorem visible {
    -- Invariant 2 (Visibility) and the TLA+'s `Visibility`: of two commands committed with
    -- conflicting payloads other than `Nop`, one is among the dependencies of the other.
    invariant visibility :
      ∀ (p q : Replica) (i j : tId) (r1 r2 : tRec), p.st[i]? = some r1 → q.st[j]? = some r2 →
        i ≠ j → r1.phase = tPhase.Committed → r2.phase = tPhase.Committed →
        r1.cmd ≠ 1 → r2.cmd ≠ 1 → conflicts r1.cmd r2.cmd = true → i ∈ r2.dep ∨ j ∈ r1.dep
  }

  Proof {
    prove config ;
    prove senders using config ;
    prove routing using config, senders ;
    prove sizes ;
    prove leaders ;
    prove conflict_facts ;
    prove set_facts ;
    prove owners using leaders ;
    prove stages using owners ;
    prove records ;
    prove preaccepts using owners ;
    prove validations using candidates ;
    prove inits using config, senders, owners, preaccepts, validations, candidates ;
    prove prereplies using records, inits ;
    prove candidates using records, inits, prereplies ;
    prove values using records, owners, preaccepts, validations, candidates, payloads, kept ;
    prove payloads using records, candidates, values, kept ;
    prove kept using records, values, payloads ;
    prove voters using records ;
    prove witnesses ;
    prove ordering using config, senders, records, preaccepts, inits, values, voters,
      conflict_facts, set_facts, owners ;
    prove phase1 using owners, stages, records, inits, voters ;
    prove votes using config, senders, leaders, owners, stages, records, phase1 ;
    prove promises using config, senders, records, voters, votes ;
    prove repliers using promises ;
    prove recovery using config, senders, records, promises, repliers ;
    prove accepted using config, senders, leaders, owners, stages, votes ;
    prove decisions using config, leaders, owners, stages, records, inits, votes, accepted ;
    prove committed using config, leaders, owners, stages, records, inits, votes, accepted,
      decisions ;
    prove reported using leaders, owners, stages, committed ;
    prove evidence using owners ;
    prove outcomes using owners, stages ;
    prove validated using owners, stages ;
    prove belated using owners, stages ;
    prove invalidated using leaders, owners, stages, committed ;
    prove waiting using config, leaders, owners, evidence ;
    prove entries using inits, validations, candidates, set_facts ;
    prove com_entries using leaders, owners, stages, validations, candidates, set_facts,
      committed, entries ;
    prove fastpath using records, promises ;
    prove safety using config, senders, sizes, leaders, conflict_facts, owners, stages, records,
      inits, prereplies, candidates, values, voters, ordering, phase1, votes, promises, recovery,
      decisions, committed, reported, evidence, outcomes, validated, belated, invalidated,
      waiting, entries, com_entries, fastpath, witnesses, accepted ;
    prove vacc using config, senders, leaders, owners, votes ;
    prove vval using owners, records ;
    prove vrc using recovery ;
    prove vwitness ;
    prove vdecided using config, senders, sizes, leaders, conflict_facts, owners, stages, records,
      inits, prereplies, candidates, values, voters, ordering, phase1, votes, promises, recovery,
      decisions, committed, reported, evidence, outcomes, validated, belated, invalidated,
      waiting, entries, com_entries, fastpath, witnesses, accepted, vacc ;
    prove vorder using config, senders, sizes, leaders, conflict_facts, owners, stages, records,
      inits, prereplies, candidates, values, voters, ordering, phase1, votes, promises, recovery,
      decisions, committed, reported, evidence, outcomes, validated, belated, invalidated,
      waiting, entries, com_entries, fastpath, witnesses, accepted, vacc, vval, preaccepts,
      validations ;
    prove visible using config, senders, sizes, leaders, conflict_facts, owners, stages, records,
      inits, prereplies, candidates, values, voters, ordering, phase1, votes, promises, recovery,
      decisions, committed, reported, evidence, outcomes, validated, belated, invalidated,
      waiting, entries, com_entries, fastpath, witnesses, accepted, safety, vacc, vval, vrc,
      vwitness, vdecided, vorder ;
  }

end EPaxos

#gen_module EPaxos
#pwf        EPaxos
