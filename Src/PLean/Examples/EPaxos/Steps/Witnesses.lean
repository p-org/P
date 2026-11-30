/-
EPaxos*: the obligations of the lemma `witnesses` (the message behind an entry of a record), each with the premises it needs, part 1 of 5.
-/
import Examples.EPaxos.Witness

namespace EPaxos
open PLean Std.WP

/-! Checked proofs only: a goal whose solver proof crush cannot replay is left open, and closed
here (see `Examples/EPaxos/Witness.lean`). -/
set_option pverify.trust "reconstruct"

/-- `pre_voted` after a replica `dst` pre-accepts `c` and answers: the shape the obligation
leaves. The new record's reply is the one just sent. -/
theorem pre_voted_after_preaccept (g : GW) (dst snd : MachineRef) (c : tId) (d : PSet tId)
    (hlogs : ∀ (j : Nat), g.clock ≤ j → g.log j = none)
    (hpv : ∀ (r : Nat), (g.machines r).state = some S.Replica_Run → ∀ (i : tId) (rec : tRec),
      (g.machines r).fields.Replica_st.get i = some rec → rec.phase = tPhase.PreAccepted →
      ∃ id src target b,
        g.log id = some { src := src, dst := target, ev := E.ePreAcceptOK b } ∧
          b.sender = r ∧ b.cid = i)
    {ref : MachineRef} {i : tId} {rec new : tRec}
    (hph : rec.phase = tPhase.PreAccepted)
    (hst : (if ref = dst then (g.machines dst).state else (g.machines ref).state) =
      some S.Replica_Run)
    (hrec : (if ref = dst then
        if i = c then some new else (g.machines dst).fields.Replica_st.get i
      else (g.machines ref).fields.Replica_st.get i) = some rec) :
    ∃ id src target b,
      (if g.clock ≤ id ∧ id < g.clock + 1 then
        if id = g.clock then
          some { src := dst, dst := snd,
                 ev := E.ePreAcceptOK { sender := dst, cid := c, deps := d } }
        else none
      else g.log id) = some { src := src, dst := target, ev := E.ePreAcceptOK b } ∧
        b.sender = ref ∧ b.cid = i := by
  by_cases hnew : ref = dst ∧ i = c
  · obtain ⟨h1, h2⟩ := hnew
    refine ⟨g.clock, dst, snd, { sender := dst, cid := c, deps := d }, ?_, h1.symm, h2.symm⟩
    rw [if_pos' (show g.clock ≤ g.clock ∧ g.clock < g.clock + 1 from ⟨Nat.le_refl _, Nat.lt_succ_self _⟩),
      if_pos' rfl]
  · have hr : (g.machines ref).state = some S.Replica_Run ∧
        (g.machines ref).fields.Replica_st.get i = some rec := by
      by_cases h : ref = dst
      · subst h
        have hi : ¬ i = c := fun hi => hnew ⟨rfl, hi⟩
        rw [if_pos' rfl] at hst hrec
        rw [if_neg' hi] at hrec
        exact ⟨hst, hrec⟩
      · rw [if_neg' h] at hst hrec
        exact ⟨hst, hrec⟩
    obtain ⟨id, src, tgt, b, hl, hs, hc⟩ := hpv ref hr.1 i rec hr.2 hph
    have hlt : ¬ (g.clock ≤ id ∧ id < g.clock + 1) := by
      rintro ⟨hge, -⟩
      rw [hlogs id hge] at hl
      cases hl
    exact ⟨id, src, tgt, b, by rw [if_neg' hlt]; exact hl, hs, hc⟩

witnesses_step eValidateOK =>
  have hu : ∀ (a : tRc) (y : tInv), y ∈ unionInv a.inv pl.inv ↔ y ∈ a.inv ∨ y ∈ pl.inv :=
    fun a y => unionInv_mem _ _ _
  clear_premises
  pverify_auto

witnesses_step ePreAccept =>
  clear_premises
  pverify_auto
  all_goals first
    | (apply pre_voted_after_preaccept g dst pl.sender pl.cid _ (by assumption) (by assumption)
        <;> assumption)
    | witness_close

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eValidateOK_correct_witnesses
  Replica.Run.ePreAccept_correct_witnesses

end EPaxos
