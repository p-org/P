/-
EPaxos*: the obligations of the lemma `accepted` (accepted records and the replies that report them), each with the premises it needs, part 1 of 2.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

accepted_frame eSubmit ePreAccept ePreAcceptOK eAcceptOK eCommit eRecover eRecoverOK eValidate
  eValidateOK eWaiting eDecideAccept eStartRecover

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eSubmit_correct_accepted
  Replica.Run.ePreAccept_correct_accepted Replica.Run.ePreAcceptOK_correct_accepted
  Replica.Run.eAcceptOK_correct_accepted Replica.Run.eCommit_correct_accepted
  Replica.Run.eRecover_correct_accepted Replica.Run.eRecoverOK_correct_accepted
  Replica.Run.eValidate_correct_accepted Replica.Run.eValidateOK_correct_accepted
  Replica.Run.eWaiting_correct_accepted Replica.Run.eDecideAccept_correct_accepted
  Replica.Run.eStartRecover_correct_accepted Replica.Run.entry_correct_accepted
  Env.Run.entry_correct_accepted

end EPaxos
