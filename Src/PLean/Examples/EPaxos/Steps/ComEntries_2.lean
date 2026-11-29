/-
EPaxos*: the obligations of the lemma `com_entries` (the entries of a `ValidateOK` for committed commands), each with the premises it needs, part 2 of 2.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

com_entries_step eSubmit =>
  have p_leader_zero := leaders.leader_zero h_leaders
  have p_validateok_sub := entries.validateok_sub h_entries
  clear_premises
  pverify_auto

com_entries_step eValidate =>
  have key := com_entries_key g h_set_facts h_committed dst hst pl.cid pl.cmd pl.deps
  have k1 := fun y hy hc => (key y hy hc).1
  have k2 := fun y hy hc ly dd hly hdd => ((key y hy hc).2.1 ly dd hly hdd).1
  have k3 := fun y hy hc ly dd hly hdd => ((key y hy hc).2.1 ly dd hly hdd).2.1
  have k4 := fun y hy hc ly dd hly hdd => ((key y hy hc).2.1 ly dd hly hdd).2.2.1
  have k5 := fun y hy hc ly dd hly hdd => ((key y hy hc).2.1 ly dd hly hdd).2.2.2
  have k6 := fun y hy hc ly hly hl hn => ((key y hy hc).2.2.1 ly hly hl hn).1
  have k7 := fun y hy hc ly hly hl hn => ((key y hy hc).2.2.1 ly hly hl hn).2
  have k8 := fun y hy hc ly fx hly hn h0 hfx =>
    ((key y hy hc).2.2.2 ly fx hly hn h0 hfx).1
  have k9 := fun y hy hc ly fx hly hn h0 hfx =>
    ((key y hy hc).2.2.2 ly fx hly hn h0 hfx).2.1
  have k10 := fun y hy hc ly fx hly hn h0 hfx =>
    ((key y hy hc).2.2.2 ly fx hly hn h0 hfx).2.2
  clear key
  have p_validate_value := validations.validate_value h_validations
  clear_premises
  pverify_auto

com_entries_step eDecidePreAccept =>
  have p_slow_started := stages.slow_started h_stages
  have p_fast_done := stages.fast_done h_stages
  clear_premises
  pverify_auto

com_entries_step eDecideRecover =>
  have fresh := no_entry_at g h_owners h_stages hT dst hst
  have key := fun (c : Int) (d : PSet tId) =>
    com_entries_key g h_set_facts h_committed dst hst pl c d
  have k1 := fun c d y hy hc => (key c d y hy hc).1
  have k2 := fun c d y hy hc ly dd hly hdd => ((key c d y hy hc).2.1 ly dd hly hdd).1
  have k3 := fun c d y hy hc ly dd hly hdd => ((key c d y hy hc).2.1 ly dd hly hdd).2.1
  have k4 := fun c d y hy hc ly dd hly hdd => ((key c d y hy hc).2.1 ly dd hly hdd).2.2.1
  have k5 := fun c d y hy hc ly dd hly hdd => ((key c d y hy hc).2.1 ly dd hly hdd).2.2.2
  have k6 := fun c d y hy hc ly hly hl hn => ((key c d y hy hc).2.2.1 ly hly hl hn).1
  have k7 := fun c d y hy hc ly hly hl hn => ((key c d y hy hc).2.2.1 ly hly hl hn).2
  have k8 := fun c d y hy hc ly fx hly hn h0 hfx =>
    ((key c d y hy hc).2.2.2 ly fx hly hn h0 hfx).1
  have k9 := fun c d y hy hc ly fx hly hn h0 hfx =>
    ((key c d y hy hc).2.2.2 ly fx hly hn h0 hfx).2.1
  have k10 := fun c d y hy hc ly fx hly hn h0 hfx =>
    ((key c d y hy hc).2.2.2 ly fx hly hn h0 hfx).2.2
  clear key
  have p_rc_cand := candidates.rc_cand h_candidates
  clear_premises
  pverify_auto

com_entries_step eDecideValidate =>
  have fresh := no_entry_at g h_owners h_stages hT dst hst
  clear_premises
  pverify_auto

com_entries_step eWaitCommitted =>
  have fresh := no_entry_at g h_owners h_stages hT dst hst
  clear_premises
  pverify_auto

com_entries_step eWaitClear =>
  have fresh := no_entry_at g h_owners h_stages hT dst hst
  clear_premises
  pverify_auto

com_entries_step eWaitWaiting =>
  have fresh := no_entry_at g h_owners h_stages hT dst hst
  clear_premises
  pverify_auto

com_entries_step eWaitLate =>
  have fresh := no_entry_at g h_owners h_stages hT dst hst
  clear_premises
  pverify_auto

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eSubmit_correct_com_entries
  Replica.Run.eValidate_correct_com_entries Replica.Run.eDecidePreAccept_correct_com_entries
  Replica.Run.eDecideRecover_correct_com_entries Replica.Run.eDecideValidate_correct_com_entries
  Replica.Run.eWaitCommitted_correct_com_entries Replica.Run.eWaitClear_correct_com_entries
  Replica.Run.eWaitWaiting_correct_com_entries Replica.Run.eWaitLate_correct_com_entries

end EPaxos
