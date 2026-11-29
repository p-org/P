/-
EPaxos*: the obligations of the lemma `evidence` (the quorums behind a recovery and a decision), each with the premises it needs.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

evidence_frame eSubmit ePreAccept ePreAcceptOK eAccept eAcceptOK eCommit eRecover eRecoverOK
  eValidate eValidateOK eWaiting eDecidePreAccept eDecideAccept eStartRecover eDecideValidate
  eWaitCommitted eWaitClear eWaitWaiting

evidence_step eDecideRecover =>
  have h1 := owners.rc_owner h_owners
  clear_premises
  pverify_auto

evidence_step eWaitLate =>
  have h1 := owners.rc_owner h_owners
  clear_premises
  pverify_auto

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eSubmit_correct_evidence
  Replica.Run.ePreAccept_correct_evidence Replica.Run.ePreAcceptOK_correct_evidence
  Replica.Run.eAccept_correct_evidence Replica.Run.eAcceptOK_correct_evidence
  Replica.Run.eCommit_correct_evidence Replica.Run.eRecover_correct_evidence
  Replica.Run.eRecoverOK_correct_evidence Replica.Run.eValidate_correct_evidence
  Replica.Run.eValidateOK_correct_evidence Replica.Run.eWaiting_correct_evidence
  Replica.Run.eDecidePreAccept_correct_evidence Replica.Run.eDecideAccept_correct_evidence
  Replica.Run.eStartRecover_correct_evidence Replica.Run.eDecideValidate_correct_evidence
  Replica.Run.eWaitCommitted_correct_evidence Replica.Run.eWaitClear_correct_evidence
  Replica.Run.eWaitWaiting_correct_evidence Replica.Run.entry_correct_evidence
  Env.Run.entry_correct_evidence Replica.Run.eDecideRecover_correct_evidence
  Replica.Run.eWaitLate_correct_evidence

end EPaxos
