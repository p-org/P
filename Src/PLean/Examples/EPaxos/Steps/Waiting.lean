/-
EPaxos*: the obligations of the lemma `waiting` (`Waiting` messages), each with the premises it needs.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

waiting_frame eSubmit ePreAccept ePreAcceptOK eAccept eAcceptOK eCommit eRecover eRecoverOK
  eValidate eValidateOK eWaiting eDecidePreAccept eDecideAccept eDecideRecover eWaitCommitted
  eWaitClear eWaitWaiting eWaitLate

waiting_step eStartRecover =>
  have h1 := leaders.leader_owner h_leaders
  clear_premises
  pverify_auto

waiting_step eDecideValidate =>
  have hme : dst ∈ replicas := (config.replicas_kind h_config dst).mpr hst
  have h1 := owners.rc_owner h_owners
  have h2 := evidence.rc_validating h_evidence
  have h3 := evidence.rc_quorum h_evidence
  clear_premises
  pverify_auto

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eSubmit_correct_waiting
  Replica.Run.ePreAccept_correct_waiting Replica.Run.ePreAcceptOK_correct_waiting
  Replica.Run.eAccept_correct_waiting Replica.Run.eAcceptOK_correct_waiting
  Replica.Run.eCommit_correct_waiting Replica.Run.eRecover_correct_waiting
  Replica.Run.eRecoverOK_correct_waiting Replica.Run.eValidate_correct_waiting
  Replica.Run.eValidateOK_correct_waiting Replica.Run.eWaiting_correct_waiting
  Replica.Run.eDecidePreAccept_correct_waiting Replica.Run.eDecideAccept_correct_waiting
  Replica.Run.eDecideRecover_correct_waiting Replica.Run.eWaitCommitted_correct_waiting
  Replica.Run.eWaitClear_correct_waiting Replica.Run.eWaitWaiting_correct_waiting
  Replica.Run.eWaitLate_correct_waiting Replica.Run.entry_correct_waiting
  Env.Run.entry_correct_waiting Replica.Run.eStartRecover_correct_waiting
  Replica.Run.eDecideValidate_correct_waiting

end EPaxos
