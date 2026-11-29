/-
EPaxos*: the obligations of the lemma `com_entries` (the entries of a `ValidateOK` for committed commands), each with the premises it needs, part 1 of 2.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

com_entries_frame ePreAccept ePreAcceptOK eAccept eAcceptOK eCommit eRecover eRecoverOK
  eValidateOK eWaiting eDecideAccept eStartRecover

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.ePreAccept_correct_com_entries
  Replica.Run.ePreAcceptOK_correct_com_entries Replica.Run.eAccept_correct_com_entries
  Replica.Run.eAcceptOK_correct_com_entries Replica.Run.eCommit_correct_com_entries
  Replica.Run.eRecover_correct_com_entries Replica.Run.eRecoverOK_correct_com_entries
  Replica.Run.eValidateOK_correct_com_entries Replica.Run.eWaiting_correct_com_entries
  Replica.Run.eDecideAccept_correct_com_entries Replica.Run.eStartRecover_correct_com_entries
  Replica.Run.entry_correct_com_entries Env.Run.entry_correct_com_entries

end EPaxos
