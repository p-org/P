/-
EPaxos*: the obligations of the lemma `voters` (what a `PreAcceptOK` says about its sender), each with the premises it needs.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

voters_frame eSubmit ePreAcceptOK eAccept eAcceptOK eCommit eRecover eRecoverOK eValidateOK
  eWaiting eDecidePreAccept eDecideAccept eStartRecover eDecideValidate eWaitCommitted eWaitClear
  eWaitWaiting eWaitLate

voters_step ePreAccept =>
  have h1 := records.preaccept_cmd h_records
  clear_premises
  pverify_auto

voters_step eValidate =>
  have h1 := records.validate_cmd h_records
  clear_premises
  pverify_auto

voters_step eDecideRecover =>
  have h1 := records.rc_pcmd h_records
  clear_premises
  pverify_auto

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eSubmit_correct_voters
  Replica.Run.ePreAcceptOK_correct_voters Replica.Run.eAccept_correct_voters
  Replica.Run.eAcceptOK_correct_voters Replica.Run.eCommit_correct_voters
  Replica.Run.eRecover_correct_voters Replica.Run.eRecoverOK_correct_voters
  Replica.Run.eValidateOK_correct_voters Replica.Run.eWaiting_correct_voters
  Replica.Run.eDecidePreAccept_correct_voters Replica.Run.eDecideAccept_correct_voters
  Replica.Run.eStartRecover_correct_voters Replica.Run.eDecideValidate_correct_voters
  Replica.Run.eWaitCommitted_correct_voters Replica.Run.eWaitClear_correct_voters
  Replica.Run.eWaitWaiting_correct_voters Replica.Run.eWaitLate_correct_voters
  Replica.Run.entry_correct_voters Env.Run.entry_correct_voters
  Replica.Run.ePreAccept_correct_voters Replica.Run.eValidate_correct_voters
  Replica.Run.eDecideRecover_correct_voters

end EPaxos
