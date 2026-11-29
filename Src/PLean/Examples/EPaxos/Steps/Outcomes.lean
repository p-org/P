/-
EPaxos*: the obligations of the lemma `outcomes` (a recovery that ended at lines 54 to 56, or 80), each with the premises it needs.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

outcomes_frame eSubmit ePreAccept ePreAcceptOK eAccept eAcceptOK eCommit eRecover eValidate
  eValidateOK eWaiting eDecideAccept eStartRecover eDecideRecover eDecideValidate eWaitCommitted
  eWaitClear eWaitWaiting eWaitLate

outcomes_step eRecoverOK =>
  have p_ac_ended := stages.ac_ended h_stages
  clear_premises
  pverify_auto

outcomes_step eDecidePreAccept =>
  have p_rc_owner := owners.rc_owner h_owners
  clear_premises
  pverify_auto

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eSubmit_correct_outcomes
  Replica.Run.ePreAccept_correct_outcomes Replica.Run.ePreAcceptOK_correct_outcomes
  Replica.Run.eAccept_correct_outcomes Replica.Run.eAcceptOK_correct_outcomes
  Replica.Run.eCommit_correct_outcomes Replica.Run.eRecover_correct_outcomes
  Replica.Run.eValidate_correct_outcomes Replica.Run.eValidateOK_correct_outcomes
  Replica.Run.eWaiting_correct_outcomes Replica.Run.eDecideAccept_correct_outcomes
  Replica.Run.eStartRecover_correct_outcomes Replica.Run.eDecideRecover_correct_outcomes
  Replica.Run.eDecideValidate_correct_outcomes Replica.Run.eWaitCommitted_correct_outcomes
  Replica.Run.eWaitClear_correct_outcomes Replica.Run.eWaitWaiting_correct_outcomes
  Replica.Run.eWaitLate_correct_outcomes Replica.Run.entry_correct_outcomes
  Env.Run.entry_correct_outcomes Replica.Run.eRecoverOK_correct_outcomes
  Replica.Run.eDecidePreAccept_correct_outcomes

end EPaxos
