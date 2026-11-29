/-
EPaxos*: the obligations of the lemma `values` (payloads other than `⊥` and `Nop`, in a record and in a proposal), each with the premises it needs.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

values_frame ePreAcceptOK eAcceptOK eRecover eRecoverOK eValidateOK eWaiting eDecideAccept
  eStartRecover eWaitCommitted eWaitWaiting

values_step eSubmit =>
  have p_pa_owner := owners.pa_owner h_owners
  clear_premises
  pverify_auto

values_step ePreAccept =>
  have p_preaccept_sub := preaccepts.preaccept_sub h_preaccepts
  have p_preaccept_value := preaccepts.preaccept_value h_preaccepts
  clear_premises
  pverify_auto

values_step eAccept =>
  have p_accept_csub := payloads.accept_csub h_payloads
  have p_accept_cvalue := payloads.accept_cvalue h_payloads
  clear_premises
  pverify_auto

values_step eCommit =>
  have p_commit_csub := payloads.commit_csub h_payloads
  have p_commit_cvalue := payloads.commit_cvalue h_payloads
  clear_premises
  pverify_auto

values_step eValidate =>
  have p_validate_sub := validations.validate_sub h_validations
  have p_validate_value := validations.validate_value h_validations
  clear_premises
  pverify_auto

values_step eDecidePreAccept =>
  have p_rec_seen := records.rec_seen h_records
  clear_premises
  pverify_auto

values_step eDecideRecover =>
  have p_rc_vsub := kept.rc_vsub h_kept
  have p_rc_vvalue := kept.rc_vvalue h_kept
  have p_rc_cand_sub := candidates.rc_cand_sub h_candidates
  have p_rc_cand := candidates.rc_cand h_candidates
  clear_premises
  pverify_auto

values_step eDecideValidate =>
  have p_rc_validating_pany := records.rc_validating_pany h_records
  have p_rc_cand_sub := candidates.rc_cand_sub h_candidates
  have p_rc_cand := candidates.rc_cand h_candidates
  clear_premises
  pverify_auto

values_step eWaitClear =>
  have p_rc_validating_pany := records.rc_validating_pany h_records
  have p_rc_cand_sub := candidates.rc_cand_sub h_candidates
  have p_rc_cand := candidates.rc_cand h_candidates
  clear_premises
  pverify_auto

values_step eWaitLate =>
  have p_rc_lsub := kept.rc_lsub h_kept
  have p_rc_lvalue := kept.rc_lvalue h_kept
  clear_premises
  pverify_auto

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.ePreAcceptOK_correct_values
  Replica.Run.eAcceptOK_correct_values Replica.Run.eRecover_correct_values
  Replica.Run.eRecoverOK_correct_values Replica.Run.eValidateOK_correct_values
  Replica.Run.eWaiting_correct_values Replica.Run.eDecideAccept_correct_values
  Replica.Run.eStartRecover_correct_values Replica.Run.eWaitCommitted_correct_values
  Replica.Run.eWaitWaiting_correct_values Replica.Run.entry_correct_values
  Env.Run.entry_correct_values Replica.Run.eSubmit_correct_values
  Replica.Run.ePreAccept_correct_values Replica.Run.eAccept_correct_values
  Replica.Run.eCommit_correct_values Replica.Run.eValidate_correct_values
  Replica.Run.eDecidePreAccept_correct_values Replica.Run.eDecideRecover_correct_values
  Replica.Run.eDecideValidate_correct_values Replica.Run.eWaitClear_correct_values
  Replica.Run.eWaitLate_correct_values

end EPaxos
