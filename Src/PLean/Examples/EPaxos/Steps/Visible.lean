/-
EPaxos*: the obligations of the theorem `visible` (Invariant 2). The steps that commit take the
lemmas of `Examples/EPaxos/Visibility.lean` in place of the invariants; the other steps commit
nothing, and `visibility` carries over on its own.
-/
import Examples.EPaxos.Visibility

namespace EPaxos
open PLean Std.WP

set_option hygiene false in
/-- The lemmas of `VInv`, from the premises. -/
local macro "theVInv" : term =>
  `(({ hva := h_vacc, hvv := h_vval, hvr := h_vrc, hvw := h_vwitness, hvd := h_vdecided,
       hvo := h_vorder } : VInv g))

visible_step eSubmit => clear_premises; pverify_auto
visible_step ePreAccept => clear_premises; pverify_auto
visible_step ePreAcceptOK => clear_premises; pverify_auto
visible_step eAccept => clear_premises; pverify_auto
visible_step eAcceptOK => clear_premises; pverify_auto

visible_step eCommit =>
  have key := vkey_commit g theInv h_safety theVInv i src dst pl hlog
  dsimp only [VisAgainst] at key
  clear_premises
  pverify_auto

visible_step eRecover => clear_premises; pverify_auto
visible_step eRecoverOK => clear_premises; pverify_auto
visible_step eValidate => clear_premises; pverify_auto
visible_step eValidateOK => clear_premises; pverify_auto
visible_step eWaiting => clear_premises; pverify_auto

visible_step eDecidePreAccept =>
  have key := vkey_fast g theInv h_safety theVInv dst hst
  dsimp only [VisAgainst] at key
  clear_premises
  pverify_auto

visible_step eDecideAccept =>
  have key := vkey_accept g theInv h_safety theVInv dst hst
  dsimp only [VisAgainst] at key
  clear_premises
  pverify_auto

visible_step eStartRecover => clear_premises; pverify_auto

visible_step eDecideRecover =>
  have key := vkey_recover g theInv h_safety theVInv dst hst
  dsimp only [VisAgainst] at key
  clear_premises
  pverify_auto

visible_step eDecideValidate => clear_premises; pverify_auto
visible_step eWaitCommitted => clear_premises; pverify_auto
visible_step eWaitClear => clear_premises; pverify_auto
visible_step eWaitWaiting => clear_premises; pverify_auto

visible_step eWaitLate =>
  have key := vkey_late g theInv h_safety theVInv dst hst
  dsimp only [VisAgainst] at key
  clear_premises
  pverify_auto

visible_entry Replica => clear_premises; pverify_auto
visible_entry Env => clear_premises; pverify_auto

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eSubmit_correct_visible
  Replica.Run.ePreAccept_correct_visible Replica.Run.ePreAcceptOK_correct_visible
  Replica.Run.eAccept_correct_visible Replica.Run.eAcceptOK_correct_visible
  Replica.Run.eCommit_correct_visible Replica.Run.eRecover_correct_visible
  Replica.Run.eRecoverOK_correct_visible Replica.Run.eValidate_correct_visible
  Replica.Run.eValidateOK_correct_visible Replica.Run.eWaiting_correct_visible
  Replica.Run.eDecidePreAccept_correct_visible Replica.Run.eDecideAccept_correct_visible
  Replica.Run.eStartRecover_correct_visible Replica.Run.eDecideRecover_correct_visible
  Replica.Run.eDecideValidate_correct_visible Replica.Run.eWaitCommitted_correct_visible
  Replica.Run.eWaitClear_correct_visible Replica.Run.eWaitWaiting_correct_visible
  Replica.Run.eWaitLate_correct_visible Replica.Run.entry_correct_visible
  Env.Run.entry_correct_visible

end EPaxos
