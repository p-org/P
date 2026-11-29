/-
EPaxos*: the obligations of the lemma `vval` (a replica that answered a `Validate` keeps a
payload and an initial payload), each with the premises it needs.
-/
import Examples.EPaxos.Visibility

namespace EPaxos
open PLean Std.WP

set_option hygiene false in
/-- What `dst`'s recoveries propose: a payload other than `⊥`, at a ballot above 0. -/
local macro "rc_facts" : tactic => `(tactic| (
  have hb1 : ∀ k : tKey, k ∈ (g.machines dst).fields.Replica_rc → k.bal ≥ 1 :=
    fun k hk => (owners.rc_owner h_owners ⟨dst⟩ hst k hk).1
  have hvc : ∀ (k : tKey) (a : tRc), (g.machines dst).fields.Replica_rc.get k = some a →
      (a.com = true ∨ a.acc = true) → a.vcmd ≠ 0 :=
    fun k a ha h => records.rc_vcmd h_records ⟨dst⟩ hst k a ha h
  have hpc : ∀ (k : tKey) (a : tRc), (g.machines dst).fields.Replica_rc.get k = some a →
      a.pany = true → a.pcmd ≠ 0 :=
    fun k a ha h => (records.rc_pcmd h_records ⟨dst⟩ hst k a ha h).1
  have hpy : ∀ (k : tKey) (a : tRc), (g.machines dst).fields.Replica_rc.get k = some a →
      (a.stage = 1 ∨ a.stage = 2) → a.pany = true :=
    fun k a ha h => records.rc_validating_pany h_records ⟨dst⟩ hst k a ha h
  have hlc : ∀ (k : tKey) (a : tRc), (g.machines dst).fields.Replica_rc.get k = some a →
      a.late = true → (a.lphase = tPhase.Committed ∨ a.lphase = tPhase.Accepted) → a.lcmd ≠ 0 :=
    fun k a ha h1 h2 => records.rc_lcmd h_records ⟨dst⟩ hst k a ha h1 h2))

vval_step eSubmit => clear_premises; pverify_auto
vval_step ePreAccept => clear_premises; pverify_auto
vval_step ePreAcceptOK => clear_premises; pverify_auto

vval_step eAccept =>
  have hc0 : pl.cmd ≠ 0 := records.accept_cmd h_records ⟨i, src, dst, E.eAccept pl⟩ ⟨pl, rfl⟩ hlog
  clear_premises
  pverify_auto

vval_step eAcceptOK => clear_premises; pverify_auto

vval_step eCommit =>
  have hc0 : pl.cmd ≠ 0 := records.commit_cmd h_records ⟨i, src, dst, E.eCommit pl⟩ ⟨pl, rfl⟩ hlog
  clear_premises
  pverify_auto

vval_step eRecover => clear_premises; pverify_auto
vval_step eRecoverOK => clear_premises; pverify_auto

vval_step eValidate =>
  have hc0 : pl.cmd ≠ 0 :=
    (records.validate_cmd h_records ⟨i, src, dst, E.eValidate pl⟩ ⟨pl, rfl⟩ hlog).1
  clear_premises
  pverify_auto

vval_step eValidateOK => clear_premises; pverify_auto
vval_step eWaiting => clear_premises; pverify_auto
vval_step eDecidePreAccept => clear_premises; pverify_auto
vval_step eDecideAccept => clear_premises; pverify_auto
vval_step eStartRecover => clear_premises; pverify_auto
vval_step eDecideRecover => rc_facts; clear_premises; pverify_auto
vval_step eDecideValidate => rc_facts; clear_premises; pverify_auto
vval_step eWaitCommitted => clear_premises; pverify_auto
vval_step eWaitClear => rc_facts; clear_premises; pverify_auto
vval_step eWaitWaiting => clear_premises; pverify_auto
vval_step eWaitLate => rc_facts; clear_premises; pverify_auto
vval_entry Replica => clear_premises; pverify_auto
vval_entry Env => clear_premises; pverify_auto

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eSubmit_correct_vval Replica.Run.ePreAccept_correct_vval
  Replica.Run.ePreAcceptOK_correct_vval Replica.Run.eAccept_correct_vval
  Replica.Run.eAcceptOK_correct_vval Replica.Run.eCommit_correct_vval
  Replica.Run.eRecover_correct_vval Replica.Run.eRecoverOK_correct_vval
  Replica.Run.eValidate_correct_vval Replica.Run.eValidateOK_correct_vval
  Replica.Run.eWaiting_correct_vval Replica.Run.eDecidePreAccept_correct_vval
  Replica.Run.eDecideAccept_correct_vval Replica.Run.eStartRecover_correct_vval
  Replica.Run.eDecideRecover_correct_vval Replica.Run.eDecideValidate_correct_vval
  Replica.Run.eWaitCommitted_correct_vval Replica.Run.eWaitClear_correct_vval
  Replica.Run.eWaitWaiting_correct_vval Replica.Run.eWaitLate_correct_vval
  Replica.Run.entry_correct_vval Env.Run.entry_correct_vval

end EPaxos
