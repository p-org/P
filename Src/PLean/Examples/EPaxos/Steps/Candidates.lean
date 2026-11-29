/-
EPaxos*: the obligations of the lemma `candidates` (the value a recovery may come to validate), each with the premises it needs.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

candidates_frame eSubmit ePreAccept ePreAcceptOK eAccept eAcceptOK eCommit eRecover eValidate
  eValidateOK eWaiting eDecidePreAccept eDecideAccept eDecideRecover eDecideValidate
  eWaitCommitted eWaitClear eWaitWaiting eWaitLate

candidates_step eRecoverOK =>
  have p_recok_pre_rep := prereplies.recok_pre_rep h_prereplies
  have p_recok_pre_sub := prereplies.recok_pre_sub h_prereplies
  have p_recok_pre_value := prereplies.recok_pre_value h_prereplies
  have p_recok_pre_deps := prereplies.recok_pre_deps h_prereplies
  clear_premises
  pverify_auto

candidates_step eStartRecover =>
  have p_rec_pre := records.rec_pre h_records
  have p_rec_seen := records.rec_seen h_records
  have p_init_rep := inits.init_rep h_inits
  have p_init_sub := inits.init_sub h_inits
  have p_init_value := inits.init_value h_inits
  have p_init_deps := inits.init_deps h_inits
  clear_premises
  pverify_auto

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eSubmit_correct_candidates
  Replica.Run.ePreAccept_correct_candidates Replica.Run.ePreAcceptOK_correct_candidates
  Replica.Run.eAccept_correct_candidates Replica.Run.eAcceptOK_correct_candidates
  Replica.Run.eCommit_correct_candidates Replica.Run.eRecover_correct_candidates
  Replica.Run.eValidate_correct_candidates Replica.Run.eValidateOK_correct_candidates
  Replica.Run.eWaiting_correct_candidates Replica.Run.eDecidePreAccept_correct_candidates
  Replica.Run.eDecideAccept_correct_candidates Replica.Run.eDecideRecover_correct_candidates
  Replica.Run.eDecideValidate_correct_candidates Replica.Run.eWaitCommitted_correct_candidates
  Replica.Run.eWaitClear_correct_candidates Replica.Run.eWaitWaiting_correct_candidates
  Replica.Run.eWaitLate_correct_candidates Replica.Run.entry_correct_candidates
  Env.Run.entry_correct_candidates Replica.Run.eRecoverOK_correct_candidates
  Replica.Run.eStartRecover_correct_candidates

end EPaxos
