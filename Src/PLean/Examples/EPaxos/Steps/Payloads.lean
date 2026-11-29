/-
EPaxos*: the obligations of the lemma `payloads` (payloads other than `⊥` and `Nop`, in a message), each with the premises it needs.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

payloads_frame eSubmit ePreAccept ePreAcceptOK eAccept eAcceptOK eCommit eRecoverOK eValidate
  eValidateOK eWaiting eWaitCommitted eWaitWaiting

payloads_step eRecover =>
  have p_rec_csub := values.rec_csub h_values
  have p_rec_cvalue := values.rec_cvalue h_values
  clear_premises
  pverify_auto

payloads_step eDecidePreAccept =>
  have p_rec_seen := records.rec_seen h_records
  have p_rec_csub := values.rec_csub h_values
  have p_rec_cvalue := values.rec_cvalue h_values
  clear_premises
  pverify_auto

payloads_step eDecideAccept =>
  have p_rec_seen := records.rec_seen h_records
  have p_rec_csub := values.rec_csub h_values
  have p_rec_cvalue := values.rec_cvalue h_values
  clear_premises
  pverify_auto

payloads_step eStartRecover =>
  have p_rec_csub := values.rec_csub h_values
  have p_rec_cvalue := values.rec_cvalue h_values
  clear_premises
  pverify_auto

payloads_step eDecideRecover =>
  have p_rc_vsub := kept.rc_vsub h_kept
  have p_rc_vvalue := kept.rc_vvalue h_kept
  clear_premises
  pverify_auto

payloads_step eDecideValidate =>
  have p_rc_validating_pany := records.rc_validating_pany h_records
  have p_rc_cand_sub := candidates.rc_cand_sub h_candidates
  have p_rc_cand := candidates.rc_cand h_candidates
  clear_premises
  pverify_auto

payloads_step eWaitClear =>
  have p_rc_validating_pany := records.rc_validating_pany h_records
  have p_rc_cand_sub := candidates.rc_cand_sub h_candidates
  have p_rc_cand := candidates.rc_cand h_candidates
  clear_premises
  pverify_auto

payloads_step eWaitLate =>
  have p_rc_lsub := kept.rc_lsub h_kept
  have p_rc_lvalue := kept.rc_lvalue h_kept
  clear_premises
  pverify_auto

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eSubmit_correct_payloads
  Replica.Run.ePreAccept_correct_payloads Replica.Run.ePreAcceptOK_correct_payloads
  Replica.Run.eAccept_correct_payloads Replica.Run.eAcceptOK_correct_payloads
  Replica.Run.eCommit_correct_payloads Replica.Run.eRecoverOK_correct_payloads
  Replica.Run.eValidate_correct_payloads Replica.Run.eValidateOK_correct_payloads
  Replica.Run.eWaiting_correct_payloads Replica.Run.eWaitCommitted_correct_payloads
  Replica.Run.eWaitWaiting_correct_payloads Replica.Run.entry_correct_payloads
  Env.Run.entry_correct_payloads Replica.Run.eRecover_correct_payloads
  Replica.Run.eDecidePreAccept_correct_payloads Replica.Run.eDecideAccept_correct_payloads
  Replica.Run.eStartRecover_correct_payloads Replica.Run.eDecideRecover_correct_payloads
  Replica.Run.eDecideValidate_correct_payloads Replica.Run.eWaitClear_correct_payloads
  Replica.Run.eWaitLate_correct_payloads

end EPaxos
