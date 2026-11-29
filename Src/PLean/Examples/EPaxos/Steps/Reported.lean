/-
EPaxos*: the obligations of the lemma `reported` (where the value of a reply that reports a committed record comes from), each with the premises it needs.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

reported_frame ePreAccept ePreAcceptOK eAccept eAcceptOK eCommit eRecoverOK eValidate eValidateOK
  eWaiting eDecideAccept

reported_step eSubmit =>
  have p_leader_zero := leaders.leader_zero h_leaders
  clear_premises
  pverify_auto

reported_step eRecover =>
  have p_committed_leader := committed.committed_leader h_committed
  have p_committed_slow := committed.committed_slow h_committed
  have p_committed_slow_deps := committed.committed_slow_deps h_committed
  have p_committed_fast_known := committed.committed_fast_known h_committed
  have p_committed_fast := committed.committed_fast h_committed
  have p_committed_fast_deps := committed.committed_fast_deps h_committed
  clear_premises
  pverify_auto

reported_step eDecidePreAccept =>
  have p_slow_started := stages.slow_started h_stages
  have p_fast_done := stages.fast_done h_stages
  clear_premises
  pverify_auto

reported_step eStartRecover =>
  have p_committed_leader := committed.committed_leader h_committed
  have p_committed_slow := committed.committed_slow h_committed
  have p_committed_slow_deps := committed.committed_slow_deps h_committed
  have p_committed_fast_known := committed.committed_fast_known h_committed
  have p_committed_fast := committed.committed_fast h_committed
  have p_committed_fast_deps := committed.committed_fast_deps h_committed
  clear_premises
  pverify_auto

reported_step eDecideRecover =>
  have fresh := no_reported_at g h_owners h_stages hT dst hst
  clear_premises
  pverify_auto

reported_step eDecideValidate =>
  have fresh := no_reported_at g h_owners h_stages hT dst hst
  clear_premises
  pverify_auto

reported_step eWaitCommitted =>
  have fresh := no_reported_at g h_owners h_stages hT dst hst
  clear_premises
  pverify_auto

reported_step eWaitClear =>
  have fresh := no_reported_at g h_owners h_stages hT dst hst
  clear_premises
  pverify_auto

reported_step eWaitWaiting =>
  have fresh := no_reported_at g h_owners h_stages hT dst hst
  clear_premises
  pverify_auto

reported_step eWaitLate =>
  have fresh := no_reported_at g h_owners h_stages hT dst hst
  clear_premises
  pverify_auto

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.ePreAccept_correct_reported
  Replica.Run.ePreAcceptOK_correct_reported Replica.Run.eAccept_correct_reported
  Replica.Run.eAcceptOK_correct_reported Replica.Run.eCommit_correct_reported
  Replica.Run.eRecoverOK_correct_reported Replica.Run.eValidate_correct_reported
  Replica.Run.eValidateOK_correct_reported Replica.Run.eWaiting_correct_reported
  Replica.Run.eDecideAccept_correct_reported Replica.Run.entry_correct_reported
  Env.Run.entry_correct_reported Replica.Run.eSubmit_correct_reported
  Replica.Run.eRecover_correct_reported Replica.Run.eDecidePreAccept_correct_reported
  Replica.Run.eStartRecover_correct_reported Replica.Run.eDecideRecover_correct_reported
  Replica.Run.eDecideValidate_correct_reported Replica.Run.eWaitCommitted_correct_reported
  Replica.Run.eWaitClear_correct_reported Replica.Run.eWaitWaiting_correct_reported
  Replica.Run.eWaitLate_correct_reported

end EPaxos
