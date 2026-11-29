/-
EPaxos*: the obligations of the theorem `safety`. The steps that propose or decide take the
lemmas of `Examples/EPaxos/Agreement.lean` in place of the invariants; the other steps decide
nothing, and `safety` carries over on its own. (Part 1 of 2.)
-/
import Examples.EPaxos.Agreement

namespace EPaxos
open PLean Std.WP

safety_step eSubmit =>
  safety_halves
  clear_premises
  pverify_auto

safety_step ePreAccept =>
  safety_halves
  clear_premises
  pverify_auto

safety_step ePreAcceptOK =>
  safety_halves
  clear_premises
  pverify_auto

safety_step eAccept =>
  safety_halves
  clear_premises
  pverify_auto

safety_step eAcceptOK =>
  safety_halves
  clear_premises
  pverify_auto

safety_step eCommit =>
  have key := commit_key g (Inv.of_prem hInv) hT ⟨i, src, dst, E.eCommit pl⟩ ⟨pl, rfl⟩ hlog
  simp only [imp_and, forall_and] at key
  safety_halves
  clear_premises
  pverify_auto

safety_step eRecover =>
  safety_halves
  clear_premises
  pverify_auto

safety_step eRecoverOK =>
  safety_halves
  clear_premises
  pverify_auto

safety_step eValidate =>
  safety_halves
  clear_premises
  pverify_auto

safety_step eValidateOK =>
  safety_halves
  clear_premises
  pverify_auto

safety_step eWaiting =>
  safety_halves
  clear_premises
  pverify_auto

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eSubmit_correct_safety Replica.Run.ePreAccept_correct_safety
  Replica.Run.ePreAcceptOK_correct_safety Replica.Run.eAccept_correct_safety
  Replica.Run.eAcceptOK_correct_safety Replica.Run.eCommit_correct_safety
  Replica.Run.eRecover_correct_safety Replica.Run.eRecoverOK_correct_safety
  Replica.Run.eValidate_correct_safety Replica.Run.eValidateOK_correct_safety
  Replica.Run.eWaiting_correct_safety

end EPaxos
