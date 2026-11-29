/-
EPaxos*: the obligations of the lemma `votes` (`Accept`s and votes), each with the premises it needs, part 2 of 2.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

votes_step eAccept =>
  have h1 := records.rec_bal h_records
  clear_premises
  pverify_auto

votes_step eCommit =>
  have h1 := records.rec_bal h_records
  clear_premises
  pverify_auto

votes_step eRecover =>
  have h1 := records.rec_bal h_records
  have h2 := owners.ac_recovery h_owners
  clear_premises
  pverify_auto

votes_step eDecidePreAccept =>
  have h1 := leaders.leader_zero h_leaders
  have h2 := owners.pa_owner h_owners
  have h3 := owners.ac_owner h_owners
  have h4 := stages.slow_started h_stages
  clear_premises
  pverify_auto

votes_step eDecideRecover =>
  have h1 := owners.rc_owner h_owners
  have h2 := owners.ac_owner h_owners
  have h3 := stages.ac_ended h_stages
  have h4 := records.rec_bal h_records
  clear_premises
  pverify_auto

votes_step eDecideValidate =>
  have h1 := owners.rc_owner h_owners
  have h2 := owners.ac_owner h_owners
  have h3 := stages.ac_ended h_stages
  have h4 := records.rec_bal h_records
  clear_premises
  pverify_auto

votes_step eWaitCommitted =>
  have h1 := owners.rc_owner h_owners
  have h2 := owners.ac_owner h_owners
  have h3 := stages.ac_ended h_stages
  have h4 := records.rec_bal h_records
  clear_premises
  pverify_auto

votes_step eWaitClear =>
  have h1 := owners.rc_owner h_owners
  have h2 := owners.ac_owner h_owners
  have h3 := stages.ac_ended h_stages
  have h4 := records.rec_bal h_records
  clear_premises
  pverify_auto

votes_step eWaitWaiting =>
  have h1 := owners.rc_owner h_owners
  have h2 := owners.ac_owner h_owners
  have h3 := stages.ac_ended h_stages
  have h4 := records.rec_bal h_records
  clear_premises
  pverify_auto

votes_step eWaitLate =>
  have h1 := owners.rc_owner h_owners
  have h2 := owners.ac_owner h_owners
  have h3 := stages.ac_ended h_stages
  have h4 := records.rec_bal h_records
  clear_premises
  pverify_auto

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eAccept_correct_votes Replica.Run.eCommit_correct_votes
  Replica.Run.eRecover_correct_votes Replica.Run.eDecidePreAccept_correct_votes
  Replica.Run.eDecideRecover_correct_votes Replica.Run.eDecideValidate_correct_votes
  Replica.Run.eWaitCommitted_correct_votes Replica.Run.eWaitClear_correct_votes
  Replica.Run.eWaitWaiting_correct_votes Replica.Run.eWaitLate_correct_votes

end EPaxos
