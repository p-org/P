/-
EPaxos*: the obligations of the lemma `votes` (`Accept`s and votes), each with the premises it needs, part 1 of 2.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

votes_frame eSubmit ePreAccept ePreAcceptOK eAcceptOK eRecoverOK eValidate eValidateOK eWaiting
  eDecideAccept eStartRecover

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eSubmit_correct_votes Replica.Run.ePreAccept_correct_votes
  Replica.Run.ePreAcceptOK_correct_votes Replica.Run.eAcceptOK_correct_votes
  Replica.Run.eRecoverOK_correct_votes Replica.Run.eValidate_correct_votes
  Replica.Run.eValidateOK_correct_votes Replica.Run.eWaiting_correct_votes
  Replica.Run.eDecideAccept_correct_votes Replica.Run.eStartRecover_correct_votes
  Replica.Run.entry_correct_votes Env.Run.entry_correct_votes

end EPaxos
