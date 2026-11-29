/-
EPaxos*: the obligations of the lemma `recovery` (the replies to a `Recover`), each with the premises it needs, part 2 of 3.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

recovery_step eRecover =>
  have h1 := repliers.rc_acks_known h_repliers
  have h2 := repliers.rc_acks_promised h_repliers
  have h3 := repliers.rc_late_known h_repliers
  have h4 := repliers.rc_late_promised h_repliers
  clear_premises
  pverify_auto

recovery_step eDecidePreAccept =>
  clear_premises
  pverify_auto

recovery_step eDecideAccept =>
  clear_premises
  pverify_auto

recovery_step eDecideValidate =>
  clear_premises
  pverify_auto

recovery_step eWaitCommitted =>
  clear_premises
  pverify_auto

recovery_step eWaitClear =>
  clear_premises
  pverify_auto

recovery_step eWaitWaiting =>
  clear_premises
  pverify_auto

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eRecover_correct_recovery
  Replica.Run.eDecidePreAccept_correct_recovery Replica.Run.eDecideAccept_correct_recovery
  Replica.Run.eDecideValidate_correct_recovery Replica.Run.eWaitCommitted_correct_recovery
  Replica.Run.eWaitClear_correct_recovery Replica.Run.eWaitWaiting_correct_recovery

end EPaxos
