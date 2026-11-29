/-
EPaxos*: the obligations of the lemma `phase1` (the replies to a `PreAccept`), each with the premises it needs, part 2 of 2.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

phase1_step eSubmit =>
  have h1 := owners.pa_owner h_owners
  have h2 := owners.ac_start h_owners
  have h3 := voters.preok_known h_voters
  clear_premises
  pverify_auto

phase1_step ePreAcceptOK =>
  have hvo := h_voters
  have h1 := stages.fast_done h_stages
  have h2 := stages.slow_started h_stages
  have hu : ∀ (a : tPa) (x : tId),
      (g.machines dst).fields.Replica_pa.get pl.cid = some a →
      (x ∈ unionOf a.udeps pl.deps ↔ x ∈ a.udeps ∨ x ∈ pl.deps) :=
    fun a x _ => unionOf_mem _ _ _
  clear_premises
  pverify_auto

phase1_step eDecidePreAccept =>
  have h1 := records.rec_pre h_records
  have h2 := records.rec_seen h_records
  have h3 := inits.init_value h_inits
  clear_premises
  pverify_auto

phase1_step eDecideRecover =>
  have h1 := owners.rc_owner h_owners
  clear_premises
  pverify_auto

phase1_step eDecideValidate =>
  have h1 := owners.rc_owner h_owners
  clear_premises
  pverify_auto

phase1_step eWaitCommitted =>
  have h1 := owners.rc_owner h_owners
  clear_premises
  pverify_auto

phase1_step eWaitClear =>
  have h1 := owners.rc_owner h_owners
  clear_premises
  pverify_auto

phase1_step eWaitWaiting =>
  have h1 := owners.rc_owner h_owners
  clear_premises
  pverify_auto

phase1_step eWaitLate =>
  have h1 := owners.rc_owner h_owners
  clear_premises
  pverify_auto

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eSubmit_correct_phase1
  Replica.Run.ePreAcceptOK_correct_phase1 Replica.Run.eDecidePreAccept_correct_phase1
  Replica.Run.eDecideRecover_correct_phase1 Replica.Run.eDecideValidate_correct_phase1
  Replica.Run.eWaitCommitted_correct_phase1 Replica.Run.eWaitClear_correct_phase1
  Replica.Run.eWaitWaiting_correct_phase1 Replica.Run.eWaitLate_correct_phase1

end EPaxos
