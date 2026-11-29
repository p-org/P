/-
EPaxos*: the obligations of the lemma `recovery` (the replies to a `Recover`), each with the premises it needs, part 1 of 3.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

recovery_frame eSubmit ePreAccept ePreAcceptOK eAccept eAcceptOK eCommit eValidate eValidateOK
  eWaiting

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eSubmit_correct_recovery
  Replica.Run.ePreAccept_correct_recovery Replica.Run.ePreAcceptOK_correct_recovery
  Replica.Run.eAccept_correct_recovery Replica.Run.eAcceptOK_correct_recovery
  Replica.Run.eCommit_correct_recovery Replica.Run.eValidate_correct_recovery
  Replica.Run.eValidateOK_correct_recovery Replica.Run.eWaiting_correct_recovery
  Replica.Run.entry_correct_recovery Env.Run.entry_correct_recovery

end EPaxos
