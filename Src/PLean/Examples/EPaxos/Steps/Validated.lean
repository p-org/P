/-
EPaxos*: the obligations of the lemma `validated` (a recovery that ended after its validation), each with the premises it needs.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

validated_frame eSubmit ePreAccept ePreAcceptOK eAccept eAcceptOK eCommit eRecover eValidate
  eWaiting eDecideAccept eStartRecover eDecideValidate eWaitCommitted eWaitClear eWaitWaiting
  eWaitLate
validated_step eRecoverOK =>
  have p_ac_ended := stages.ac_ended h_stages
  clear_premises
  pverify_auto

validated_step eValidateOK =>
  have p_ac_ended := stages.ac_ended h_stages
  clear_premises
  pverify_auto

validated_step eDecidePreAccept =>
  have p_rc_owner := owners.rc_owner h_owners
  clear_premises
  pverify_auto

validated_step eDecideRecover =>
  have p_ac_ended := stages.ac_ended h_stages
  clear_premises
  pverify_auto

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eSubmit_correct_validated
  Replica.Run.ePreAccept_correct_validated Replica.Run.ePreAcceptOK_correct_validated
  Replica.Run.eAccept_correct_validated Replica.Run.eAcceptOK_correct_validated
  Replica.Run.eCommit_correct_validated Replica.Run.eRecover_correct_validated
  Replica.Run.eValidate_correct_validated Replica.Run.eWaiting_correct_validated
  Replica.Run.eDecideAccept_correct_validated Replica.Run.eStartRecover_correct_validated
  Replica.Run.eDecideValidate_correct_validated Replica.Run.eWaitCommitted_correct_validated
  Replica.Run.eWaitClear_correct_validated Replica.Run.eWaitWaiting_correct_validated
  Replica.Run.eWaitLate_correct_validated Replica.Run.entry_correct_validated
  Env.Run.entry_correct_validated Replica.Run.eRecoverOK_correct_validated
  Replica.Run.eValidateOK_correct_validated Replica.Run.eDecidePreAccept_correct_validated
  Replica.Run.eDecideRecover_correct_validated

end EPaxos
