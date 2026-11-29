/-
EPaxos*: the obligations of the lemma `repliers` (the senders of the replies a recovery keeps), each with the premises it needs.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

repliers_frame eSubmit ePreAccept ePreAcceptOK eAccept eAcceptOK eCommit eRecover eValidate
  eValidateOK eWaiting eDecidePreAccept eDecideAccept eStartRecover eDecideRecover eDecideValidate
  eWaitCommitted eWaitClear eWaitWaiting eWaitLate

repliers_step eRecoverOK =>
  have h1 := promises.promise_known h_promises
  have h2 := promises.promise_recorded h_promises
  clear_premises
  pverify_auto

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eSubmit_correct_repliers
  Replica.Run.ePreAccept_correct_repliers Replica.Run.ePreAcceptOK_correct_repliers
  Replica.Run.eAccept_correct_repliers Replica.Run.eAcceptOK_correct_repliers
  Replica.Run.eCommit_correct_repliers Replica.Run.eRecover_correct_repliers
  Replica.Run.eValidate_correct_repliers Replica.Run.eValidateOK_correct_repliers
  Replica.Run.eWaiting_correct_repliers Replica.Run.eDecidePreAccept_correct_repliers
  Replica.Run.eDecideAccept_correct_repliers Replica.Run.eStartRecover_correct_repliers
  Replica.Run.eDecideRecover_correct_repliers Replica.Run.eDecideValidate_correct_repliers
  Replica.Run.eWaitCommitted_correct_repliers Replica.Run.eWaitClear_correct_repliers
  Replica.Run.eWaitWaiting_correct_repliers Replica.Run.eWaitLate_correct_repliers
  Replica.Run.entry_correct_repliers Env.Run.entry_correct_repliers
  Replica.Run.eRecoverOK_correct_repliers

end EPaxos
