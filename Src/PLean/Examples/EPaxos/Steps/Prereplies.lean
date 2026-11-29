/-
EPaxos*: the obligations of the lemma `prereplies` (a reply that reports a pre-accepted record), each with the premises it needs.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

prereplies_frame eSubmit ePreAccept ePreAcceptOK eAccept eAcceptOK eCommit eRecoverOK eValidate
  eValidateOK eWaiting eDecidePreAccept eDecideAccept eDecideRecover eDecideValidate
  eWaitCommitted eWaitClear eWaitWaiting eWaitLate

prereplies_step eRecover =>
  have p_rec_pre := records.rec_pre h_records
  have p_rec_seen := records.rec_seen h_records
  have p_init_rep := inits.init_rep h_inits
  have p_init_sub := inits.init_sub h_inits
  have p_init_value := inits.init_value h_inits
  have p_init_deps := inits.init_deps h_inits
  clear_premises
  pverify_auto

prereplies_step eStartRecover =>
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

attribute [pverifyProof] Replica.Run.eSubmit_correct_prereplies
  Replica.Run.ePreAccept_correct_prereplies Replica.Run.ePreAcceptOK_correct_prereplies
  Replica.Run.eAccept_correct_prereplies Replica.Run.eAcceptOK_correct_prereplies
  Replica.Run.eCommit_correct_prereplies Replica.Run.eRecoverOK_correct_prereplies
  Replica.Run.eValidate_correct_prereplies Replica.Run.eValidateOK_correct_prereplies
  Replica.Run.eWaiting_correct_prereplies Replica.Run.eDecidePreAccept_correct_prereplies
  Replica.Run.eDecideAccept_correct_prereplies Replica.Run.eDecideRecover_correct_prereplies
  Replica.Run.eDecideValidate_correct_prereplies Replica.Run.eWaitCommitted_correct_prereplies
  Replica.Run.eWaitClear_correct_prereplies Replica.Run.eWaitWaiting_correct_prereplies
  Replica.Run.eWaitLate_correct_prereplies Replica.Run.entry_correct_prereplies
  Env.Run.entry_correct_prereplies Replica.Run.eRecover_correct_prereplies
  Replica.Run.eStartRecover_correct_prereplies

end EPaxos
