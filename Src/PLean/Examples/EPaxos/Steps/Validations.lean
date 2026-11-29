/-
EPaxos*: the obligations of the lemma `validations` (a `Validate` and its command's initial coordinator), each with the premises it needs.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

validations_frame eSubmit ePreAccept ePreAcceptOK eAccept eAcceptOK eCommit eRecover eRecoverOK
  eValidate eValidateOK eWaiting eDecidePreAccept eDecideAccept eStartRecover eDecideValidate
  eWaitCommitted eWaitClear eWaitWaiting eWaitLate

validations_step eDecideRecover =>
  have p_rc_cand_rep := candidates.rc_cand_rep h_candidates
  have p_rc_cand_sub := candidates.rc_cand_sub h_candidates
  have p_rc_cand := candidates.rc_cand h_candidates
  have p_rc_cand_deps := candidates.rc_cand_deps h_candidates
  clear_premises
  pverify_auto

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eSubmit_correct_validations
  Replica.Run.ePreAccept_correct_validations Replica.Run.ePreAcceptOK_correct_validations
  Replica.Run.eAccept_correct_validations Replica.Run.eAcceptOK_correct_validations
  Replica.Run.eCommit_correct_validations Replica.Run.eRecover_correct_validations
  Replica.Run.eRecoverOK_correct_validations Replica.Run.eValidate_correct_validations
  Replica.Run.eValidateOK_correct_validations Replica.Run.eWaiting_correct_validations
  Replica.Run.eDecidePreAccept_correct_validations Replica.Run.eDecideAccept_correct_validations
  Replica.Run.eStartRecover_correct_validations Replica.Run.eDecideValidate_correct_validations
  Replica.Run.eWaitCommitted_correct_validations Replica.Run.eWaitClear_correct_validations
  Replica.Run.eWaitWaiting_correct_validations Replica.Run.eWaitLate_correct_validations
  Replica.Run.entry_correct_validations Env.Run.entry_correct_validations
  Replica.Run.eDecideRecover_correct_validations

end EPaxos
