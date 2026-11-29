/-
EPaxos*: the obligations of the lemma `fastpath` (the initial coordinator after the fast path), each with the premises it needs.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

fastpath_frame eSubmit ePreAccept ePreAcceptOK eAccept eAcceptOK eCommit eRecover eRecoverOK
  eValidate eValidateOK eWaiting eDecideAccept eStartRecover eDecideRecover eDecideValidate
  eWaitCommitted eWaitClear eWaitWaiting eWaitLate

fastpath_step eDecidePreAccept =>
  have h1 := promises.promise_recorded h_promises
  have h2 := records.recok_abal h_records
  clear_premises
  pverify_auto

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eSubmit_correct_fastpath
  Replica.Run.ePreAccept_correct_fastpath Replica.Run.ePreAcceptOK_correct_fastpath
  Replica.Run.eAccept_correct_fastpath Replica.Run.eAcceptOK_correct_fastpath
  Replica.Run.eCommit_correct_fastpath Replica.Run.eRecover_correct_fastpath
  Replica.Run.eRecoverOK_correct_fastpath Replica.Run.eValidate_correct_fastpath
  Replica.Run.eValidateOK_correct_fastpath Replica.Run.eWaiting_correct_fastpath
  Replica.Run.eDecideAccept_correct_fastpath Replica.Run.eStartRecover_correct_fastpath
  Replica.Run.eDecideRecover_correct_fastpath Replica.Run.eDecideValidate_correct_fastpath
  Replica.Run.eWaitCommitted_correct_fastpath Replica.Run.eWaitClear_correct_fastpath
  Replica.Run.eWaitWaiting_correct_fastpath Replica.Run.eWaitLate_correct_fastpath
  Replica.Run.entry_correct_fastpath Env.Run.entry_correct_fastpath
  Replica.Run.eDecidePreAccept_correct_fastpath

end EPaxos
