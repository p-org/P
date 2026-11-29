/-
EPaxos*: the obligations of the lemma `kept` (payloads other than `⊥` and `Nop`, in the replies a recovery keeps), each with the premises it needs.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

kept_frame eSubmit ePreAccept ePreAcceptOK eAccept eAcceptOK eCommit eRecover eValidate
  eValidateOK eWaiting eDecidePreAccept eDecideAccept eDecideRecover eDecideValidate
  eWaitCommitted eWaitClear eWaitWaiting eWaitLate

kept_step eRecoverOK =>
  have p_recok_cmd := records.recok_cmd h_records
  have p_recok_csub := payloads.recok_csub h_payloads
  have p_recok_cvalue := payloads.recok_cvalue h_payloads
  clear_premises
  pverify_auto

kept_step eStartRecover =>
  have p_rec_seen := records.rec_seen h_records
  have p_rec_csub := values.rec_csub h_values
  have p_rec_cvalue := values.rec_cvalue h_values
  clear_premises
  pverify_auto

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eSubmit_correct_kept Replica.Run.ePreAccept_correct_kept
  Replica.Run.ePreAcceptOK_correct_kept Replica.Run.eAccept_correct_kept
  Replica.Run.eAcceptOK_correct_kept Replica.Run.eCommit_correct_kept
  Replica.Run.eRecover_correct_kept Replica.Run.eValidate_correct_kept
  Replica.Run.eValidateOK_correct_kept Replica.Run.eWaiting_correct_kept
  Replica.Run.eDecidePreAccept_correct_kept Replica.Run.eDecideAccept_correct_kept
  Replica.Run.eDecideRecover_correct_kept Replica.Run.eDecideValidate_correct_kept
  Replica.Run.eWaitCommitted_correct_kept Replica.Run.eWaitClear_correct_kept
  Replica.Run.eWaitWaiting_correct_kept Replica.Run.eWaitLate_correct_kept
  Replica.Run.entry_correct_kept Env.Run.entry_correct_kept Replica.Run.eRecoverOK_correct_kept
  Replica.Run.eStartRecover_correct_kept

end EPaxos
