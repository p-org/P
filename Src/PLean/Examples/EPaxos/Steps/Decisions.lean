/-
EPaxos*: the obligations of the lemma `decisions` (where the value of a `Commit` comes from), each with the premises it needs.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

decisions_frame ePreAccept ePreAcceptOK eAccept eAcceptOK eCommit eRecover eRecoverOK eValidate
  eValidateOK eWaiting eStartRecover

decisions_step eSubmit =>
  have p_leader_zero := leaders.leader_zero h_leaders
  clear_premises
  pverify_auto

decisions_step eDecidePreAccept =>
  have hme : dst ∈ replicas := (config.replicas_kind h_config dst).mpr hst
  have p_leader_zero := leaders.leader_zero h_leaders
  have p_pa_owner := owners.pa_owner h_owners
  have p_ac_owner := owners.ac_owner h_owners
  have p_slow_started := stages.slow_started h_stages
  have p_fast_done := stages.fast_done h_stages
  have p_rec_pre := records.rec_pre h_records
  have p_rec_seen := records.rec_seen h_records
  have p_init_value := inits.init_value h_inits
  have p_init_deps := inits.init_deps h_inits
  clear_premises
  pverify_auto

decisions_step eDecideAccept =>
  have hme : dst ∈ replicas := (config.replicas_kind h_config dst).mpr hst
  have p_leader_zero := leaders.leader_zero h_leaders
  have p_pa_owner := owners.pa_owner h_owners
  have p_ac_owner := owners.ac_owner h_owners
  have p_own_vote := votes.own_vote h_votes
  have p_accepted_value := accepted.accepted_value h_accepted
  have p_accepted_deps := accepted.accepted_deps h_accepted
  clear_premises
  pverify_auto

decisions_step eDecideRecover =>
  have hme : dst ∈ replicas := (config.replicas_kind h_config dst).mpr hst
  have un_bal := unended_bal g h_owners h_stages dst hst
  have un_leader := unended_leader g h_owners h_stages dst hst
  have un_free := unended_free g h_owners h_stages dst hst
  have sole := sole_holder g h_owners dst hst
  have fresh := no_commit_at g h_owners h_stages hT dst hst
  clear_premises
  pverify_auto

decisions_step eDecideValidate =>
  have hme : dst ∈ replicas := (config.replicas_kind h_config dst).mpr hst
  have un_bal := unended_bal g h_owners h_stages dst hst
  have un_leader := unended_leader g h_owners h_stages dst hst
  have un_free := unended_free g h_owners h_stages dst hst
  have sole := sole_holder g h_owners dst hst
  have fresh := no_commit_at g h_owners h_stages hT dst hst
  clear_premises
  pverify_auto

decisions_step eWaitCommitted =>
  have hme : dst ∈ replicas := (config.replicas_kind h_config dst).mpr hst
  have un_bal := unended_bal g h_owners h_stages dst hst
  have un_leader := unended_leader g h_owners h_stages dst hst
  have un_free := unended_free g h_owners h_stages dst hst
  have sole := sole_holder g h_owners dst hst
  have fresh := no_commit_at g h_owners h_stages hT dst hst
  clear_premises
  pverify_auto

decisions_step eWaitClear =>
  have hme : dst ∈ replicas := (config.replicas_kind h_config dst).mpr hst
  have un_bal := unended_bal g h_owners h_stages dst hst
  have un_leader := unended_leader g h_owners h_stages dst hst
  have un_free := unended_free g h_owners h_stages dst hst
  have sole := sole_holder g h_owners dst hst
  have fresh := no_commit_at g h_owners h_stages hT dst hst
  clear_premises
  pverify_auto

decisions_step eWaitWaiting =>
  have hme : dst ∈ replicas := (config.replicas_kind h_config dst).mpr hst
  have un_bal := unended_bal g h_owners h_stages dst hst
  have un_leader := unended_leader g h_owners h_stages dst hst
  have un_free := unended_free g h_owners h_stages dst hst
  have sole := sole_holder g h_owners dst hst
  have fresh := no_commit_at g h_owners h_stages hT dst hst
  clear_premises
  pverify_auto

decisions_step eWaitLate =>
  have hme : dst ∈ replicas := (config.replicas_kind h_config dst).mpr hst
  have un_bal := unended_bal g h_owners h_stages dst hst
  have un_leader := unended_leader g h_owners h_stages dst hst
  have un_free := unended_free g h_owners h_stages dst hst
  have sole := sole_holder g h_owners dst hst
  have fresh := no_commit_at g h_owners h_stages hT dst hst
  clear_premises
  pverify_auto

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.ePreAccept_correct_decisions
  Replica.Run.ePreAcceptOK_correct_decisions Replica.Run.eAccept_correct_decisions
  Replica.Run.eAcceptOK_correct_decisions Replica.Run.eCommit_correct_decisions
  Replica.Run.eRecover_correct_decisions Replica.Run.eRecoverOK_correct_decisions
  Replica.Run.eValidate_correct_decisions Replica.Run.eValidateOK_correct_decisions
  Replica.Run.eWaiting_correct_decisions Replica.Run.eStartRecover_correct_decisions
  Replica.Run.entry_correct_decisions Env.Run.entry_correct_decisions
  Replica.Run.eSubmit_correct_decisions Replica.Run.eDecidePreAccept_correct_decisions
  Replica.Run.eDecideAccept_correct_decisions Replica.Run.eDecideRecover_correct_decisions
  Replica.Run.eDecideValidate_correct_decisions Replica.Run.eWaitCommitted_correct_decisions
  Replica.Run.eWaitClear_correct_decisions Replica.Run.eWaitWaiting_correct_decisions
  Replica.Run.eWaitLate_correct_decisions

end EPaxos
