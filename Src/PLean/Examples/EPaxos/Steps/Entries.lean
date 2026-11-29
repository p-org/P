/-
EPaxos*: the obligations of the lemma `entries` (the entries of a `ValidateOK`), each with the premises it needs.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

entries_frame eSubmit ePreAccept ePreAcceptOK eAccept eAcceptOK eCommit eRecover eRecoverOK
  eValidateOK eWaiting eDecidePreAccept eDecideAccept eStartRecover eDecideValidate eWaitCommitted
  eWaitClear eWaitWaiting eWaitLate

entries_step eValidate =>
  have key := entries_key g h_set_facts h_inits dst hst pl.cid pl.cmd pl.deps
  have k1 := fun y hy => (key y hy).1
  have k2 := fun y hy => (key y hy).2.1
  have k3 := fun y hy hc => ((key y hy).2.2 hc).1
  have k4 := fun y hy hc => ((key y hy).2.2 hc).2.1
  have k5 := fun y hy hc lx fx hlx hfx => (((key y hy).2.2 hc).2.2 lx fx hlx hfx).1
  have k6 := fun y hy hc lx fx hlx hfx => (((key y hy).2.2 hc).2.2 lx fx hlx hfx).2
  clear key
  have p_validate_sub := validations.validate_sub h_validations
  have p_validate_value := validations.validate_value h_validations
  have p_validate_deps := validations.validate_deps h_validations
  clear_premises
  pverify_auto

entries_step eDecideRecover =>
  have key := fun (c : Int) (d : PSet tId) => entries_key g h_set_facts h_inits dst hst pl c d
  have k1 := fun c d y hy => (key c d y hy).1
  have k2 := fun c d y hy => (key c d y hy).2.1
  have k3 := fun c d y hy hc => ((key c d y hy).2.2 hc).1
  have k4 := fun c d y hy hc => ((key c d y hy).2.2 hc).2.1
  have k5 := fun c d y hy hc lx fx hlx hfx => (((key c d y hy).2.2 hc).2.2 lx fx hlx hfx).1
  have k6 := fun c d y hy hc lx fx hlx hfx => (((key c d y hy).2.2 hc).2.2 lx fx hlx hfx).2
  clear key
  have p_rc_cand_sub := candidates.rc_cand_sub h_candidates
  have p_rc_cand := candidates.rc_cand h_candidates
  have p_rc_cand_deps := candidates.rc_cand_deps h_candidates
  clear_premises
  pverify_auto

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eSubmit_correct_entries
  Replica.Run.ePreAccept_correct_entries Replica.Run.ePreAcceptOK_correct_entries
  Replica.Run.eAccept_correct_entries Replica.Run.eAcceptOK_correct_entries
  Replica.Run.eCommit_correct_entries Replica.Run.eRecover_correct_entries
  Replica.Run.eRecoverOK_correct_entries Replica.Run.eValidateOK_correct_entries
  Replica.Run.eWaiting_correct_entries Replica.Run.eDecidePreAccept_correct_entries
  Replica.Run.eDecideAccept_correct_entries Replica.Run.eStartRecover_correct_entries
  Replica.Run.eDecideValidate_correct_entries Replica.Run.eWaitCommitted_correct_entries
  Replica.Run.eWaitClear_correct_entries Replica.Run.eWaitWaiting_correct_entries
  Replica.Run.eWaitLate_correct_entries Replica.Run.entry_correct_entries
  Env.Run.entry_correct_entries Replica.Run.eValidate_correct_entries
  Replica.Run.eDecideRecover_correct_entries

end EPaxos
