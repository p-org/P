/-
EPaxos*: the obligations of the lemma `phase1` (the replies to a `PreAccept`), each with the premises it needs, part 1 of 2.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

phase1_frame ePreAccept eAccept eAcceptOK eCommit eRecover eRecoverOK eValidate eValidateOK
  eWaiting eDecideAccept eStartRecover

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.ePreAccept_correct_phase1 Replica.Run.eAccept_correct_phase1
  Replica.Run.eAcceptOK_correct_phase1 Replica.Run.eCommit_correct_phase1
  Replica.Run.eRecover_correct_phase1 Replica.Run.eRecoverOK_correct_phase1
  Replica.Run.eValidate_correct_phase1 Replica.Run.eValidateOK_correct_phase1
  Replica.Run.eWaiting_correct_phase1 Replica.Run.eDecideAccept_correct_phase1
  Replica.Run.eStartRecover_correct_phase1 Replica.Run.entry_correct_phase1
  Env.Run.entry_correct_phase1

end EPaxos
