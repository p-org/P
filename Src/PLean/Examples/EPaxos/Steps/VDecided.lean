/-
EPaxos*: the obligations of the lemma `vdecided` (line 73: the commands of the entries were
decided with `Nop` or with dependencies that have the recovered command), each with the premises
it needs.
-/
import Examples.EPaxos.Visibility

namespace EPaxos
open PLean Std.WP

/-- `out_73_decided` carries over a step that changes no machine's kind, proposals, `PreAccept`
records or recoveries, and keeps every message sent. -/
theorem vdec_transfer (g g' : GW) (h : out_73_decided g)
    (hst : ∀ r, (g'.machines r).state = (g.machines r).state)
    (hac : ∀ r k, (g'.machines r).fields.Replica_ac.get k = (g.machines r).fields.Replica_ac.get k)
    (hpa : ∀ r x, (g'.machines r).fields.Replica_pa.get x = (g.machines r).fields.Replica_pa.get x)
    (hrc : ∀ r k, (g'.machines r).fields.Replica_rc.get k = (g.machines r).fields.Replica_rc.get k)
    (hkeep : ∀ id p, g.log id = some p → g'.log id = some p) : out_73_decided g' := by
  intro l hl k a y lj hlj fj ha hs3 hout hy hfj hni
  have hl' : is_Replica l.ref g := by
    show (g.machines l.ref).state = _; rw [← hst]; exact hl
  have hlj' : is_Replica lj.ref g := by
    show (g.machines lj.ref).state = _; rw [← hst]; exact hlj
  have ha' : (g.machines l.ref).fields.Replica_rc.get k = some a := by rw [← hrc]; exact ha
  have hfj' : (g.machines lj.ref).fields.Replica_pa.get y.cid = some fj := by rw [← hpa]; exact hfj
  obtain ⟨e, he, hs, hcid, hd⟩ := h l hl' k a y lj hlj' fj ha' hs3 hout hy hfj' hni
  exact ⟨e, he, hkeep _ _ hs, hcid,
    doneHas_frame (j := y.cid) (b := (eAcceptOK_payload_of e).ballot) (i := k.cid) hst hac hd⟩

open Lean in
set_option hygiene false in
/-- The obligation of a step that changes no machine's kind, proposals, `PreAccept` records or
recoveries: the solvers prove that much, and `vdec_transfer` the rest. -/
local macro "vdec_frame " ev:ident : command => do
  let h := mkIdent (`Replica.Run ++ ev.getId.appendAfter "_handler")
  `(vdecided_step $ev =>
      clear_premises
      intro hpe hwa hha
      have hframe : RunPost (fun g' =>
          (∀ r, (g'.machines r).state = (g.machines r).state) ∧
          (∀ r k, (g'.machines r).fields.Replica_ac.get k = (g.machines r).fields.Replica_ac.get k) ∧
          (∀ r x, (g'.machines r).fields.Replica_pa.get x = (g.machines r).fields.Replica_pa.get x) ∧
          (∀ r k, (g'.machines r).fields.Replica_rc.get k = (g.machines r).fields.Replica_rc.get k) ∧
          (∀ id p, g.log id = some p → g'.log id = some p))
          (GWorld.consume g i) dst (g.machines dst) ($h pl) := by
        clear hT; pverify_auto
      refine RunPost.mono (fun g' h => ?_) hframe
      obtain ⟨h1, h2, h3, h4, h5⟩ := h
      exact vdec_transfer g g' hT h1 h2 h3 h4 h5)

set_option hygiene false in
/-- No `AcceptOK` is of a key at which `dst` creates a proposal. -/
local macro "noacc_facts" : tactic => `(tactic| (
  have hna := noacc_unended g h_config h_owners h_stages h_vacc dst hst
  have hns := noacc_slow g h_config h_leaders h_owners h_stages h_vacc dst hst))

vdecided_step eSubmit =>
  have hfr : ¬ ({ rep := dst, num := (g.machines dst).fields.Replica_next } : tId) ∈
        (g.machines dst).fields.Replica_pa →
      ∀ (l : MachineRef) (k : tKey) (a : tRc) (y : tInv), is_Replica l g →
        (g.machines l).fields.Replica_rc.get k = some a → y ∈ a.inv →
        y.cid ≠ { rep := dst, num := (g.machines dst).fields.Replica_next } := by
    intro hfresh l k a y hl ha hy hcid
    have := entry_known g theInv l hl k a ha y hy dst hst (by rw [hcid])
    rw [hcid] at this
    exact hfresh this
  clear_premises
  pverify_auto
vdec_frame ePreAccept
vdecided_step ePreAcceptOK => clear_premises; pverify_auto
vdec_frame eAccept
vdecided_step eAcceptOK => clear_premises; pverify_auto
vdec_frame eCommit
vdec_frame eRecover
vdecided_step eRecoverOK => clear_premises; pverify_auto
vdec_frame eValidate
vdecided_step eValidateOK => clear_premises; pverify_auto
vdec_frame eWaiting
vdecided_step eDecidePreAccept => noacc_facts; clear_premises; pverify_auto
vdecided_step eDecideAccept => clear_premises; pverify_auto
vdecided_step eStartRecover => clear_premises; pverify_auto
vdecided_step eDecideRecover => noacc_facts; clear_premises; pverify_auto
vdecided_step eDecideValidate => noacc_facts; clear_premises; pverify_auto
vdecided_step eWaitCommitted => noacc_facts; clear_premises; pverify_auto

vdecided_step eWaitClear =>
  have key := vkey_clear g theInv dst hst
  simp only [JDec, DoneHas] at key
  noacc_facts
  clear_premises
  pverify_auto

vdecided_step eWaitWaiting => noacc_facts; clear_premises; pverify_auto
vdecided_step eWaitLate => noacc_facts; clear_premises; pverify_auto
vdecided_entry Replica => clear_premises; pverify_auto
vdecided_entry Env => clear_premises; pverify_auto

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eSubmit_correct_vdecided
  Replica.Run.ePreAccept_correct_vdecided Replica.Run.ePreAcceptOK_correct_vdecided
  Replica.Run.eAccept_correct_vdecided Replica.Run.eAcceptOK_correct_vdecided
  Replica.Run.eCommit_correct_vdecided Replica.Run.eRecover_correct_vdecided
  Replica.Run.eRecoverOK_correct_vdecided Replica.Run.eValidate_correct_vdecided
  Replica.Run.eValidateOK_correct_vdecided Replica.Run.eWaiting_correct_vdecided
  Replica.Run.eDecidePreAccept_correct_vdecided Replica.Run.eDecideAccept_correct_vdecided
  Replica.Run.eStartRecover_correct_vdecided Replica.Run.eDecideRecover_correct_vdecided
  Replica.Run.eDecideValidate_correct_vdecided Replica.Run.eWaitCommitted_correct_vdecided
  Replica.Run.eWaitClear_correct_vdecided Replica.Run.eWaitWaiting_correct_vdecided
  Replica.Run.eWaitLate_correct_vdecided Replica.Run.entry_correct_vdecided
  Env.Run.entry_correct_vdecided

end EPaxos
