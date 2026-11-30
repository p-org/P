/-
EPaxos*: the obligations of the lemmas `vrc` (the `ValidateOK`s a recovery counted) and
`vwitness` (the `ValidateOK` behind each), each with the premises it needs.
-/
import Examples.EPaxos.Visibility
import Examples.EPaxos.Witness

namespace EPaxos
open PLean Std.WP

/-! Checked proofs only: a goal whose solver proof crush cannot replay is left open, and closed
here (see `Examples/EPaxos/Witness.lean`). -/
set_option pverify.trust "reconstruct"

vrc_step eSubmit => clear_premises; pverify_auto
vrc_step ePreAccept => clear_premises; pverify_auto
vrc_step ePreAcceptOK => clear_premises; pverify_auto
vrc_step eAccept => clear_premises; pverify_auto
vrc_step eAcceptOK => clear_premises; pverify_auto
vrc_step eCommit => clear_premises; pverify_auto
vrc_step eRecover => clear_premises; pverify_auto
vrc_step eRecoverOK => clear_premises; pverify_auto
vrc_step eValidate => clear_premises; pverify_auto
vrc_step eValidateOK => clear_premises; pverify_auto
vrc_step eWaiting => clear_premises; pverify_auto
vrc_step eDecidePreAccept => clear_premises; pverify_auto
vrc_step eDecideAccept => clear_premises; pverify_auto
vrc_step eStartRecover => clear_premises; pverify_auto

vrc_step eDecideRecover =>
  have hself : ∀ (k : tKey) (a : tRc), (g.machines dst).fields.Replica_rc.get k = some a →
      dst ∈ a.acks := fun k a ha => recovery.rc_self h_recovery ⟨dst⟩ hst k a ha
  clear_premises
  pverify_auto

vrc_step eDecideValidate =>
  have hni : ∀ (s : PSet tInv) (y : tInv), noInv s = true → ¬ y ∈ s :=
    fun s y h => noInv_none s h y
  clear_premises
  pverify_auto

vrc_step eWaitCommitted => clear_premises; pverify_auto
vrc_step eWaitClear => clear_premises; pverify_auto
vrc_step eWaitWaiting => clear_premises; pverify_auto
vrc_step eWaitLate => clear_premises; pverify_auto
vrc_entry Replica => clear_premises; pverify_auto
vrc_entry Env => clear_premises; pverify_auto

vwitness_step eSubmit => pverify_auto
vwitness_step ePreAccept => pverify_auto
vwitness_step ePreAcceptOK => pverify_auto
vwitness_step eAccept => pverify_auto
vwitness_step eAcceptOK => pverify_auto
vwitness_step eCommit => pverify_auto
vwitness_step eRecover => pverify_auto
vwitness_step eRecoverOK => pverify_auto
vwitness_step eValidate => pverify_auto

vwitness_step eValidateOK =>
  have hu : ∀ (a : tRc) (y : tInv), y ∈ unionInv a.inv pl.inv ↔ y ∈ a.inv ∨ y ∈ pl.inv :=
    fun a y => unionInv_mem _ _ _
  pverify_auto

vwitness_step eWaiting => pverify_auto
vwitness_step eDecidePreAccept => pverify_auto
vwitness_step eDecideAccept => pverify_auto
vwitness_step eStartRecover => pverify_auto
vwitness_step eDecideRecover =>
  pverify_auto
  all_goals witness_close
vwitness_step eDecideValidate => pverify_auto
vwitness_step eWaitCommitted => pverify_auto
vwitness_step eWaitClear => pverify_auto
vwitness_step eWaitWaiting => pverify_auto
vwitness_step eWaitLate => pverify_auto
vwitness_entry Replica => pverify_auto
vwitness_entry Env => pverify_auto

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eSubmit_correct_vrc Replica.Run.ePreAccept_correct_vrc
  Replica.Run.ePreAcceptOK_correct_vrc Replica.Run.eAccept_correct_vrc
  Replica.Run.eAcceptOK_correct_vrc Replica.Run.eCommit_correct_vrc
  Replica.Run.eRecover_correct_vrc Replica.Run.eRecoverOK_correct_vrc
  Replica.Run.eValidate_correct_vrc Replica.Run.eValidateOK_correct_vrc
  Replica.Run.eWaiting_correct_vrc Replica.Run.eDecidePreAccept_correct_vrc
  Replica.Run.eDecideAccept_correct_vrc Replica.Run.eStartRecover_correct_vrc
  Replica.Run.eDecideRecover_correct_vrc Replica.Run.eDecideValidate_correct_vrc
  Replica.Run.eWaitCommitted_correct_vrc Replica.Run.eWaitClear_correct_vrc
  Replica.Run.eWaitWaiting_correct_vrc Replica.Run.eWaitLate_correct_vrc
  Replica.Run.entry_correct_vrc Env.Run.entry_correct_vrc
  Replica.Run.eSubmit_correct_vwitness Replica.Run.ePreAccept_correct_vwitness
  Replica.Run.ePreAcceptOK_correct_vwitness Replica.Run.eAccept_correct_vwitness
  Replica.Run.eAcceptOK_correct_vwitness Replica.Run.eCommit_correct_vwitness
  Replica.Run.eRecover_correct_vwitness Replica.Run.eRecoverOK_correct_vwitness
  Replica.Run.eValidate_correct_vwitness Replica.Run.eValidateOK_correct_vwitness
  Replica.Run.eWaiting_correct_vwitness Replica.Run.eDecidePreAccept_correct_vwitness
  Replica.Run.eDecideAccept_correct_vwitness Replica.Run.eStartRecover_correct_vwitness
  Replica.Run.eDecideRecover_correct_vwitness Replica.Run.eDecideValidate_correct_vwitness
  Replica.Run.eWaitCommitted_correct_vwitness Replica.Run.eWaitClear_correct_vwitness
  Replica.Run.eWaitWaiting_correct_vwitness Replica.Run.eWaitLate_correct_vwitness
  Replica.Run.entry_correct_vwitness Env.Run.entry_correct_vwitness

end EPaxos
