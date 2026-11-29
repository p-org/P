/-
EPaxos*: the obligations of the lemma `preaccepts` (a `PreAccept` and its command's initial coordinator), each with the premises it needs.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

preaccepts_frame ePreAccept ePreAcceptOK eAccept eAcceptOK eCommit eRecover eRecoverOK eValidate
  eValidateOK eWaiting eDecidePreAccept eDecideAccept eStartRecover eDecideRecover eDecideValidate
  eWaitCommitted eWaitClear eWaitWaiting eWaitLate

preaccepts_step eSubmit =>
  have p_pa_owner := owners.pa_owner h_owners
  clear_premises
  pverify_auto

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.ePreAccept_correct_preaccepts
  Replica.Run.ePreAcceptOK_correct_preaccepts Replica.Run.eAccept_correct_preaccepts
  Replica.Run.eAcceptOK_correct_preaccepts Replica.Run.eCommit_correct_preaccepts
  Replica.Run.eRecover_correct_preaccepts Replica.Run.eRecoverOK_correct_preaccepts
  Replica.Run.eValidate_correct_preaccepts Replica.Run.eValidateOK_correct_preaccepts
  Replica.Run.eWaiting_correct_preaccepts Replica.Run.eDecidePreAccept_correct_preaccepts
  Replica.Run.eDecideAccept_correct_preaccepts Replica.Run.eStartRecover_correct_preaccepts
  Replica.Run.eDecideRecover_correct_preaccepts Replica.Run.eDecideValidate_correct_preaccepts
  Replica.Run.eWaitCommitted_correct_preaccepts Replica.Run.eWaitClear_correct_preaccepts
  Replica.Run.eWaitWaiting_correct_preaccepts Replica.Run.eWaitLate_correct_preaccepts
  Replica.Run.entry_correct_preaccepts Env.Run.entry_correct_preaccepts
  Replica.Run.eSubmit_correct_preaccepts

end EPaxos
