/-
EPaxos*: the obligations of the lemma `invalidated` (the committed command that ends a recovery at line 71), each with the premises it needs.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

invalidated_frame ePreAccept ePreAcceptOK eAccept eAcceptOK eCommit eRecover eRecoverOK eValidate
  eValidateOK eWaiting eDecideAccept eStartRecover

invalidated_step eSubmit =>
  have p_leader_zero := leaders.leader_zero h_leaders
  clear_premises
  pverify_auto

invalidated_step eDecidePreAccept =>
  have p_slow_started := stages.slow_started h_stages
  have p_fast_done := stages.fast_done h_stages
  clear_premises
  pverify_auto

invalidated_step eDecideRecover =>
  have fresh := no_witness_at g h_owners h_stages hT dst hst
  clear_premises
  pverify_auto

invalidated_step eDecideValidate =>
  have fresh := no_witness_at g h_owners h_stages hT dst hst
  clear_premises
  pverify_auto

invalidated_step eWaitCommitted =>
  have fresh := no_witness_at g h_owners h_stages hT dst hst
  have p_committed_leader := committed.committed_leader h_committed
  have p_committed_slow := committed.committed_slow h_committed
  have p_committed_slow_deps := committed.committed_slow_deps h_committed
  have p_committed_fast_known := committed.committed_fast_known h_committed
  have p_committed_fast := committed.committed_fast h_committed
  have p_committed_fast_deps := committed.committed_fast_deps h_committed
  clear_premises
  pverify_auto

invalidated_step eWaitClear =>
  have fresh := no_witness_at g h_owners h_stages hT dst hst
  clear_premises
  pverify_auto

invalidated_step eWaitWaiting =>
  have fresh := no_witness_at g h_owners h_stages hT dst hst
  clear_premises
  pverify_auto

invalidated_step eWaitLate =>
  have fresh := no_witness_at g h_owners h_stages hT dst hst
  clear_premises
  pverify_auto

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.ePreAccept_correct_invalidated
  Replica.Run.ePreAcceptOK_correct_invalidated Replica.Run.eAccept_correct_invalidated
  Replica.Run.eAcceptOK_correct_invalidated Replica.Run.eCommit_correct_invalidated
  Replica.Run.eRecover_correct_invalidated Replica.Run.eRecoverOK_correct_invalidated
  Replica.Run.eValidate_correct_invalidated Replica.Run.eValidateOK_correct_invalidated
  Replica.Run.eWaiting_correct_invalidated Replica.Run.eDecideAccept_correct_invalidated
  Replica.Run.eStartRecover_correct_invalidated Replica.Run.entry_correct_invalidated
  Env.Run.entry_correct_invalidated Replica.Run.eSubmit_correct_invalidated
  Replica.Run.eDecidePreAccept_correct_invalidated Replica.Run.eDecideRecover_correct_invalidated
  Replica.Run.eDecideValidate_correct_invalidated Replica.Run.eWaitCommitted_correct_invalidated
  Replica.Run.eWaitClear_correct_invalidated Replica.Run.eWaitWaiting_correct_invalidated
  Replica.Run.eWaitLate_correct_invalidated

end EPaxos
