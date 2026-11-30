/-
EPaxos*: the obligations of the lemma `witnesses` (the message behind an entry of a record), each with the premises it needs, part 5 of 5.
-/
import Examples.EPaxos.Witness

namespace EPaxos
open PLean Std.WP

/-! The solvers prove this step, but crush cannot replay what they prove of the entries the step
adds: checked proofs only, with the goals left open closed by `witness_close` (see
`Examples/EPaxos/Witness.lean`). -/
set_option pverify.trust "reconstruct"

/-! The obligation `witnesses_step eDecideRecover` states, written out: `pverify_auto` alone uses
more heartbeats on this step than `lemma_step`'s budget (`maxHeartbeats 8000000`), which what
Lean does with the theorem after its proof then exceeds. -/
set_option maxHeartbeats 0 in
theorem Replica.Run.eDecideRecover_correct_witnesses :
    ∀ (g : GW) (i : Nat) (src dst : MachineRef) (pl : eDecideRecover_payload),
      Framework g → g.error = none → witnesses g →
      g.net i = some { src := src, dst := dst, ev := E.eDecideRecover pl } →
      g.log i = some { src := src, dst := dst, ev := E.eDecideRecover pl } →
      i < g.clock → (g.machines dst).state = some S.Replica_Run →
      (g.machines dst).pending = none → (g.machines dst).waiting = none →
      (g.machines dst).halted = false →
      RunPost (fun g' ↦ PostInv "acks_replied" (acks_replied g') ∧
          PostInv "ac_replied" (ac_replied g') ∧ PostInv "rc_replied" (rc_replied g') ∧
          PostInv "rc_lfrom" (rc_lfrom g') ∧ PostInv "waits_sent" (waits_sent g') ∧
          PostInv "inv_from" (inv_from g') ∧ PostInv "pre_voted" (pre_voted g') ∧
          PostInv "promise_pre" (promise_pre g'))
        (GWorld.consume g i) dst (g.machines dst) (Replica.Run.eDecideRecover_handler pl) := by
  intro g i src dst pl hF hE hInv hnet hlog hi hst
  have hT := hInv
  clear_premises
  pverify_auto
  all_goals witness_close

/-! The theorem of this file is an obligation of `#pverify EPaxos`: it is tagged here (see
`lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eDecideRecover_correct_witnesses

end EPaxos
