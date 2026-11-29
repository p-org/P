/-
EPaxos*: the obligations of the lemma `vacc` (an `AcceptOK` answers a proposal of the
coordinator of its ballot), each with the premises it needs.
-/
import Examples.EPaxos.Visibility

namespace EPaxos
open PLean Std.WP

set_option hygiene false in
/-- `dst` is a replica, and the coordinator of the attempts it holds the replies of. -/
local macro "coord_facts" : tactic => `(tactic| (
  have hrep : dst ∈ replicas := (config.replicas_kind h_config dst).mpr hst
  have hrcl : ∀ k : tKey, k ∈ (g.machines dst).fields.Replica_rc → dst = leader k.cid k.bal :=
    fun k hk => (owners.rc_owner h_owners ⟨dst⟩ hst k hk).2
  have hpal : ∀ i : tId, i ∈ (g.machines dst).fields.Replica_pa → dst = leader i 0 := fun i hi => by
    rw [leaders.leader_zero h_leaders]; exact owners.pa_owner h_owners ⟨dst⟩ hst i hi))

vacc_step eSubmit => clear_premises; pverify_auto
vacc_step ePreAccept => clear_premises; pverify_auto
vacc_step ePreAcceptOK => clear_premises; pverify_auto

vacc_step eAccept =>
  have ha1 : pl.sender = leader pl.cid pl.ballot :=
    votes.accept_leader h_votes ⟨i, src, dst, E.eAccept pl⟩ ⟨pl, rfl⟩ hlog
  have ha2 : ∀ (l : MachineRef), is_Replica l g → pl.sender = l →
      ({ cid := pl.cid, bal := pl.ballot } : tKey) ∈ (g.machines l).fields.Replica_ac :=
    fun l hl h => votes.accept_sender h_votes ⟨i, src, dst, E.eAccept pl⟩ ⟨pl, rfl⟩ ⟨l⟩ hl hlog h
  have ha3 : pl.sender ∈ replicas :=
    senders.accept_from h_senders ⟨i, src, dst, E.eAccept pl⟩ ⟨pl, rfl⟩ hlog
  clear_premises
  pverify_auto

vacc_step eAcceptOK => clear_premises; pverify_auto
vacc_step eCommit => clear_premises; pverify_auto
vacc_step eRecover => clear_premises; pverify_auto
vacc_step eRecoverOK => clear_premises; pverify_auto
vacc_step eValidate => clear_premises; pverify_auto
vacc_step eValidateOK => clear_premises; pverify_auto
vacc_step eWaiting => clear_premises; pverify_auto
vacc_step eDecidePreAccept => coord_facts; clear_premises; pverify_auto
vacc_step eDecideAccept => clear_premises; pverify_auto
vacc_step eStartRecover => clear_premises; pverify_auto
vacc_step eDecideRecover => coord_facts; clear_premises; pverify_auto
vacc_step eDecideValidate => coord_facts; clear_premises; pverify_auto
vacc_step eWaitCommitted => coord_facts; clear_premises; pverify_auto
vacc_step eWaitClear => coord_facts; clear_premises; pverify_auto
vacc_step eWaitWaiting => coord_facts; clear_premises; pverify_auto
vacc_step eWaitLate => coord_facts; clear_premises; pverify_auto
vacc_entry Replica => clear_premises; pverify_auto
vacc_entry Env => clear_premises; pverify_auto

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eSubmit_correct_vacc Replica.Run.ePreAccept_correct_vacc
  Replica.Run.ePreAcceptOK_correct_vacc Replica.Run.eAccept_correct_vacc
  Replica.Run.eAcceptOK_correct_vacc Replica.Run.eCommit_correct_vacc
  Replica.Run.eRecover_correct_vacc Replica.Run.eRecoverOK_correct_vacc
  Replica.Run.eValidate_correct_vacc Replica.Run.eValidateOK_correct_vacc
  Replica.Run.eWaiting_correct_vacc Replica.Run.eDecidePreAccept_correct_vacc
  Replica.Run.eDecideAccept_correct_vacc Replica.Run.eStartRecover_correct_vacc
  Replica.Run.eDecideRecover_correct_vacc Replica.Run.eDecideValidate_correct_vacc
  Replica.Run.eWaitCommitted_correct_vacc Replica.Run.eWaitClear_correct_vacc
  Replica.Run.eWaitWaiting_correct_vacc Replica.Run.eWaitLate_correct_vacc
  Replica.Run.entry_correct_vacc Env.Run.entry_correct_vacc

end EPaxos
