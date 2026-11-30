/-
EPaxos*: the obligations of the lemma `recovery` (the replies to a `Recover`), each with the premises it needs, part 3 of 3.
-/
import Examples.EPaxos.Witness

namespace EPaxos
open PLean Std.WP

/-! Checked proofs only: a goal whose solver proof crush cannot replay is left open, and closed
here (see `Examples/EPaxos/Witness.lean`). -/
set_option pverify.trust "reconstruct"

recovery_step eDecideRecover =>
  clear_premises
  pverify_auto

recovery_step eWaitLate =>
  clear_premises
  pverify_auto

recovery_step eStartRecover =>
  have h1 := promises.promise_recorded h_promises
  have h2 := promises.promise_known h_promises
  have h3 := records.rec_abal h_records
  have h4 := repliers.rc_acks_known h_repliers
  have h5 := repliers.rc_acks_promised h_repliers
  have h6 := repliers.rc_late_known h_repliers
  have h7 := repliers.rc_late_promised h_repliers
  clear_premises
  pverify_auto
  all_goals split_close

recovery_step eRecoverOK =>
  have h1 := promises.promise_unique h_promises
  have h2 := promises.promise_unique_dep h_promises
  have h3 := promises.promise_unique_init h_promises
  have h4 := records.recok_top h_records
  clear_premises
  pverify_auto
  all_goals split_close

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eDecideRecover_correct_recovery
  Replica.Run.eWaitLate_correct_recovery Replica.Run.eStartRecover_correct_recovery
  Replica.Run.eRecoverOK_correct_recovery

end EPaxos
