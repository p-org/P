/-
EPaxos*: the obligations of the lemma `inits` (a record's initial payload and dependencies), each with the premises it needs.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

inits_frame ePreAcceptOK eAccept eAcceptOK eCommit eRecover eRecoverOK eValidateOK eWaiting
  eDecidePreAccept eDecideAccept eStartRecover eDecideValidate eWaitCommitted eWaitClear
  eWaitWaiting eWaitLate

inits_step eSubmit =>
  have hme : dst ∈ replicas := (config.replicas_kind h_config dst).mpr hst
  have p_pa_owner := owners.pa_owner h_owners
  clear_premises
  pverify_auto

inits_step ePreAccept =>
  have p_preaccept_from := senders.preaccept_from h_senders
  have p_preaccept_rep := preaccepts.preaccept_rep h_preaccepts
  have p_preaccept_sub := preaccepts.preaccept_sub h_preaccepts
  have p_preaccept_value := preaccepts.preaccept_value h_preaccepts
  have p_preaccept_deps := preaccepts.preaccept_deps h_preaccepts
  clear_premises
  pverify_auto

inits_step eValidate =>
  have p_validate_rep := validations.validate_rep h_validations
  have p_validate_sub := validations.validate_sub h_validations
  have p_validate_value := validations.validate_value h_validations
  have p_validate_deps := validations.validate_deps h_validations
  clear_premises
  pverify_auto

inits_step eDecideRecover =>
  have p_rc_cand_rep := candidates.rc_cand_rep h_candidates
  have p_rc_cand_sub := candidates.rc_cand_sub h_candidates
  have p_rc_cand := candidates.rc_cand h_candidates
  have p_rc_cand_deps := candidates.rc_cand_deps h_candidates
  clear_premises
  pverify_auto

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.ePreAcceptOK_correct_inits Replica.Run.eAccept_correct_inits
  Replica.Run.eAcceptOK_correct_inits Replica.Run.eCommit_correct_inits
  Replica.Run.eRecover_correct_inits Replica.Run.eRecoverOK_correct_inits
  Replica.Run.eValidateOK_correct_inits Replica.Run.eWaiting_correct_inits
  Replica.Run.eDecidePreAccept_correct_inits Replica.Run.eDecideAccept_correct_inits
  Replica.Run.eStartRecover_correct_inits Replica.Run.eDecideValidate_correct_inits
  Replica.Run.eWaitCommitted_correct_inits Replica.Run.eWaitClear_correct_inits
  Replica.Run.eWaitWaiting_correct_inits Replica.Run.eWaitLate_correct_inits
  Replica.Run.entry_correct_inits Env.Run.entry_correct_inits Replica.Run.eSubmit_correct_inits
  Replica.Run.ePreAccept_correct_inits Replica.Run.eValidate_correct_inits
  Replica.Run.eDecideRecover_correct_inits

end EPaxos
