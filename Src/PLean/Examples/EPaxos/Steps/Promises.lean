/-
EPaxos*: the obligations of the lemma `promises` (what a `RecoverOK` says about its sender), each with the premises it needs.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

promises_frame eSubmit ePreAcceptOK eAccept eAcceptOK eCommit eRecoverOK eValidate eValidateOK
  eWaiting eDecidePreAccept eDecideAccept eDecideRecover eDecideValidate eWaitCommitted eWaitClear
  eWaitWaiting eWaitLate

promises_step ePreAccept =>
  have h1 := records.recok_abal h_records
  clear_premises
  pverify_auto

promises_step eRecover =>
  have h1 := voters.preok_known h_voters
  have h2 := voters.preok_recorded h_voters
  have h3 := voters.preok_deps h_voters
  have h4 := votes.vote_known h_votes
  have h5 := votes.vote_recorded h_votes
  clear_premises
  pverify_auto

promises_step eStartRecover =>
  have h1 := voters.preok_known h_voters
  have h2 := voters.preok_recorded h_voters
  have h3 := voters.preok_deps h_voters
  have h4 := votes.vote_known h_votes
  have h5 := votes.vote_recorded h_votes
  clear_premises
  pverify_auto

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eSubmit_correct_promises
  Replica.Run.ePreAcceptOK_correct_promises Replica.Run.eAccept_correct_promises
  Replica.Run.eAcceptOK_correct_promises Replica.Run.eCommit_correct_promises
  Replica.Run.eRecoverOK_correct_promises Replica.Run.eValidate_correct_promises
  Replica.Run.eValidateOK_correct_promises Replica.Run.eWaiting_correct_promises
  Replica.Run.eDecidePreAccept_correct_promises Replica.Run.eDecideAccept_correct_promises
  Replica.Run.eDecideRecover_correct_promises Replica.Run.eDecideValidate_correct_promises
  Replica.Run.eWaitCommitted_correct_promises Replica.Run.eWaitClear_correct_promises
  Replica.Run.eWaitWaiting_correct_promises Replica.Run.eWaitLate_correct_promises
  Replica.Run.entry_correct_promises Env.Run.entry_correct_promises
  Replica.Run.ePreAccept_correct_promises Replica.Run.eRecover_correct_promises
  Replica.Run.eStartRecover_correct_promises

end EPaxos
