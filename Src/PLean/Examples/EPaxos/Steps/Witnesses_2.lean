/-
EPaxos*: the obligations of the lemma `witnesses` (the message behind an entry of a record), each with the premises it needs, part 2 of 5.
-/
import Examples.EPaxos.Witness

namespace EPaxos
open PLean Std.WP

/-! The solvers prove these steps, but crush cannot replay what they prove of the entries the
step adds: checked proofs only, with the goals left open closed by `witness_close` (see
`Examples/EPaxos/Witness.lean`). -/
set_option pverify.trust "reconstruct"

witnesses_step eSubmit =>
  clear_premises
  pverify_auto
  all_goals witness_close

witnesses_step eWaiting =>
  clear_premises
  pverify_auto
  all_goals witness_close

witnesses_step eDecidePreAccept =>
  clear_premises
  pverify_auto
  all_goals witness_close

witnesses_step eWaitClear =>
  clear_premises
  pverify_auto
  all_goals witness_close

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eSubmit_correct_witnesses
  Replica.Run.eWaiting_correct_witnesses Replica.Run.eDecidePreAccept_correct_witnesses
  Replica.Run.eWaitClear_correct_witnesses

end EPaxos
