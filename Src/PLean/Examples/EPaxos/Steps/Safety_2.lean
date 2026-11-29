/-
EPaxos*: the obligations of the theorem `safety`. The steps that propose or decide take the
lemmas of `Examples/EPaxos/Agreement.lean` in place of the invariants; the other steps decide
nothing, and `safety` carries over on its own. (Part 2 of 2.)
-/
import Examples.EPaxos.Agreement

namespace EPaxos
open PLean Std.WP

safety_step eDecidePreAccept =>
  have key := decide_preaccept_key g (Inv.of_prem hInv) hT dst hst pl
  simp only [imp_and, forall_and] at key
  safety_halves
  clear_premises
  pverify_auto

safety_step eDecideAccept =>
  have key := decide_accept_key g (Inv.of_prem hInv) hT dst hst pl
  simp only [imp_and, forall_and] at key
  safety_halves
  clear_premises
  pverify_auto

safety_step eStartRecover =>
  safety_halves
  clear_premises
  pverify_auto

safety_step eDecideRecover =>
  have key := decide_recover_key g (Inv.of_prem hInv) hT dst hst pl
  simp only [SafeAt] at key
  simp only [imp_and, forall_and] at key
  safety_halves
  clear_premises
  pverify_auto

safety_step eDecideValidate =>
  have key := validating_key g (Inv.of_prem hInv) hT dst hst pl
  simp only [ValidFacts] at key
  simp only [imp_and, forall_and] at key
  safety_halves
  clear_premises
  pverify_auto

safety_step eWaitCommitted =>
  have key := validating_key g (Inv.of_prem hInv) hT dst hst pl.cid
  simp only [ValidFacts] at key
  simp only [imp_and, forall_and] at key
  safety_halves
  clear_premises
  pverify_auto

safety_step eWaitClear =>
  have key := validating_key g (Inv.of_prem hInv) hT dst hst pl
  simp only [ValidFacts] at key
  simp only [imp_and, forall_and] at key
  safety_halves
  clear_premises
  pverify_auto

safety_step eWaitWaiting =>
  have key := validating_key g (Inv.of_prem hInv) hT dst hst pl.cid
  simp only [ValidFacts] at key
  simp only [imp_and, forall_and] at key
  safety_halves
  clear_premises
  pverify_auto

safety_step eWaitLate =>
  have key := validating_key g (Inv.of_prem hInv) hT dst hst pl
  simp only [ValidFacts] at key
  simp only [imp_and, forall_and] at key
  safety_halves
  clear_premises
  pverify_auto

safety_entry Replica =>
  safety_halves
  clear_premises
  pverify_auto

safety_entry Env =>
  safety_halves
  clear_premises
  pverify_auto

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eDecidePreAccept_correct_safety
  Replica.Run.eDecideAccept_correct_safety Replica.Run.eStartRecover_correct_safety
  Replica.Run.eDecideRecover_correct_safety Replica.Run.eDecideValidate_correct_safety
  Replica.Run.eWaitCommitted_correct_safety Replica.Run.eWaitClear_correct_safety
  Replica.Run.eWaitWaiting_correct_safety Replica.Run.eWaitLate_correct_safety
  Replica.Run.entry_correct_safety Env.Run.entry_correct_safety

end EPaxos
