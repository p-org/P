/-
EPaxos*: the obligations of the lemma `belated` (a recovery that ended on a late reply), each with the premises it needs.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

belated_frame eSubmit ePreAccept ePreAcceptOK eAccept eAcceptOK eCommit eRecover eValidate
  eValidateOK eWaiting eDecideAccept eStartRecover eDecideRecover eDecideValidate eWaitCommitted
  eWaitClear eWaitWaiting eWaitLate

belated_step eRecoverOK =>
  have p_ac_ended := stages.ac_ended h_stages
  clear_premises
  pverify_auto

belated_step eDecidePreAccept =>
  have p_rc_owner := owners.rc_owner h_owners
  clear_premises
  pverify_auto

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eSubmit_correct_belated
  Replica.Run.ePreAccept_correct_belated Replica.Run.ePreAcceptOK_correct_belated
  Replica.Run.eAccept_correct_belated Replica.Run.eAcceptOK_correct_belated
  Replica.Run.eCommit_correct_belated Replica.Run.eRecover_correct_belated
  Replica.Run.eValidate_correct_belated Replica.Run.eValidateOK_correct_belated
  Replica.Run.eWaiting_correct_belated Replica.Run.eDecideAccept_correct_belated
  Replica.Run.eStartRecover_correct_belated Replica.Run.eDecideRecover_correct_belated
  Replica.Run.eDecideValidate_correct_belated Replica.Run.eWaitCommitted_correct_belated
  Replica.Run.eWaitClear_correct_belated Replica.Run.eWaitWaiting_correct_belated
  Replica.Run.eWaitLate_correct_belated Replica.Run.entry_correct_belated
  Env.Run.entry_correct_belated Replica.Run.eRecoverOK_correct_belated
  Replica.Run.eDecidePreAccept_correct_belated

end EPaxos
