/-
Raft: the steps that carry the protocol's argument, proved by hand as lemmas about one world.
Each obligation that takes such a step hands its lemma to `pverify_auto` in place of the
invariants the lemma uses.
-/
import Examples.Raft.Model

namespace Raft
open PLean Std.WP

/-- A Candidate that counts the vote `pl` and completes a majority: no election of its term
has been won. The majority it completes and the winner's voters share a member, who voted
for both, so the Candidate itself won, which it cannot have while still a Candidate. -/
theorem no_record_at_quorum (g : GW) (i : Nat) (src dst : MachineRef) (pl : tRequestVoteReply)
    (hq : quorum_intersection g) (hvs : votes_in_servers g) (hrvr : rvr_routing g)
    (heq : elected_quorum g) (hev : elected_voters g) (heo : elected_owner g)
    (hed : elected_disjoint g) (hen : elected_not_candidate g)
    (hlog : g.log i = some { src := src, dst := dst, ev := E.eRequestVoteReply pl })
    (hst : (g.machines dst).state = some S.Server_Candidate)
    (hterm : pl.term = (g.machines dst).fields.Server_currentTerm)
    (hgr : pl.granted = true)
    (hcard : (((g.machines dst).fields.Server_votesGranted.add pl.voter).card : Int) ≥
      (servers.card : Int) / 2 + 1)
    (F : Msg E) (hF : is_eElected F) (hsF : sent F g) :
    (eElected_payload_of F).term ≠ (g.machines dst).fields.Server_currentTerm := by
  intro hT
  have hdst : is_Server dst g := Or.inl (Or.inr hst)
  have hstate : stateOf dst g = some Server.Candidate_st := hst
  let r : Msg E := ⟨i, src, dst, E.eRequestVoteReply pl⟩
  have hr : is_eRequestVoteReply r := ⟨pl, rfl⟩
  have hsr : sent r g := hlog
  have hvoter : pl.voter ∈ servers := (hrvr r hr hsr).2
  have hnc := hen F hF ⟨dst⟩ hdst hsF
  rcases hq _ _ pl.voter (hvs ⟨dst⟩ hdst) hvoter (fun v => hev F hF v hsF) hcard (heq F hF hsF) with
    hmem | ⟨a, ha1, ha2⟩
  · have h1 : dst = (eElected_payload_of F).leader :=
      heo r hr F hF hsr hsF hgr (hterm.trans hT.symm) hmem
    exact hnc h1.symm hT hstate
  · have h1 : dst = (eElected_payload_of F).leader :=
      hed F hF ⟨dst⟩ hdst a hsF (Or.inl hstate) hT.symm ha2 ha1
    exact hnc h1.symm hT hstate

/-- A Follower `u` whose log is at most as up to date as the Candidate `c` asking for its vote
(`hok`): an entry `x` that `u` acknowledged in an earlier term than the vote's is in `c`'s log,
unless an election in between was won without it. -/
theorem grant_carries (g : GW) (i : Nat) (src u : MachineRef) (q : tRequestVote)
    (hlog : g.log i = some { src := src, dst := u, ev := E.eRequestVote q }) (hsurv : ack_survives g) (hmono : log_mono g) (hrv : rv_cand_log g)
    (hel : entry_elected g) (hext : ext g) (hlow : elog_lower g) (htb : tblock g)
    (hlm : logs_match g) (hcl : cand_log_lower g) (hfull : log_full g) (hkeys : log_keys g)
    (hpos : log_term_pos g) (hu : is_Server u g)
    (hut : (g.machines u).fields.Server_currentTerm ≤ (q).term)
    (hok : (q).lastLogTerm >
        lastTermOf (g.machines u).fields.Server_log (g.machines u).fields.Server_len ∨
      ((q).lastLogTerm =
          lastTermOf (g.machines u).fields.Server_log (g.machines u).fields.Server_len ∧
        (q).lastLogIndex ≥ (g.machines u).fields.Server_len - 1))
    (a : Msg E) (ha : is_eAppendEntriesReply a) (hsa : sent a g)
    (hsucc : (eAppendEntriesReply_payload_of a).success = true)
    (hfol : (eAppendEntriesReply_payload_of a).follower = u)
    (c : MachineRef) (hcq : (q).candidate = c)
    (hcs : (g.machines c).state = some S.Server_Candidate)
    (hct : (q).term = (g.machines c).fields.Server_currentTerm)
    (j : Int) (x : tEntry) (hj0 : 0 ≤ j) (hjm : j ≤ (eAppendEntriesReply_payload_of a).matchIndex)
    (hx : (eAppendEntriesReply_payload_of a).alog[j]? = some x)
    (hxt : x.term = (eAppendEntriesReply_payload_of a).term)
    (hcx : (g.machines c).fields.Server_log[j]? ≠ some x) :
    ∃ F, is_eElected F ∧ sent F g ∧
      (eAppendEntriesReply_payload_of a).term < (eElected_payload_of F).term ∧
      (eElected_payload_of F).term ≤ (q).term ∧
      (eElected_payload_of F).elog[j]? ≠ some x := by
  have hc : is_Server c g := Or.inl (Or.inr hcs)
  have hcst : stateOf c g = some Server.Candidate_st := hcs
  let qm : Msg E := ⟨i, src, u, E.eRequestVote q⟩
  have hq : is_eRequestVote qm := ⟨q, rfl⟩
  have hsq : sent qm g := hlog
  -- `u` still has `x`, or an election in between was won without it.
  by_cases hux : ¬ (g.machines u).fields.Server_log[j]? = some x
  · obtain ⟨F, hF, hsF, h1, h2, h3⟩ := hsurv a ha ⟨u⟩ hu j x hsa hsucc hfol hj0 hjm hx hxt hux
    exact ⟨F, hF, hsF, h1, Int.le_trans h2 hut, h3⟩
  have hux : (g.machines u).fields.Server_log[j]? = some x := Classical.byContradiction hux
  -- `u`'s last entry `y`, at `lu`.
  have hjk : 0 ≤ j ∧ j < (g.machines u).fields.Server_len := hkeys ⟨u⟩ hu j (mem_of_get hux)
  obtain ⟨lu, hlu⟩ : ∃ lu, lu = (g.machines u).fields.Server_len - 1 := ⟨_, rfl⟩
  have hlu_mem : lu ∈ (g.machines u).fields.Server_log :=
    hfull ⟨u⟩ hu lu (by omega) (show lu < (g.machines u).fields.Server_len by omega)
  obtain ⟨y, hy⟩ := get_of_mem hlu_mem
  have hlast : lastTermOf (g.machines u).fields.Server_log (g.machines u).fields.Server_len =
      y.term := lastTermOf_some (by rw [← hlu]; exact hy)
  have hxy : x.term ≤ y.term := hmono ⟨u⟩ hu j lu x y hux hy (by omega)
  have hxpos : 1 ≤ x.term := hpos ⟨u⟩ hu j x hux
  -- What the Candidate advertised: its last index and term.
  have hrvc : (q).lastLogIndex = (g.machines c).fields.Server_len - 1 ∧
      (q).lastLogTerm =
        lastTermOf (g.machines c).fields.Server_log (g.machines c).fields.Server_len :=
    hrv qm hq ⟨c⟩ hc hsq hcq hct hcst
  rw [hlast] at hok
  -- The Candidate's last entry `z`, at `lc`.
  have hcpos : 0 < (g.machines c).fields.Server_len := by
    apply Classical.byContradiction
    intro hcn
    have hnone : (g.machines c).fields.Server_log[(g.machines c).fields.Server_len - 1]? = none := by
      cases h : (g.machines c).fields.Server_log[(g.machines c).fields.Server_len - 1]? with
      | none => rfl
      | some w =>
        have : 0 ≤ (g.machines c).fields.Server_len - 1 ∧
            (g.machines c).fields.Server_len - 1 < (g.machines c).fields.Server_len :=
          hkeys ⟨c⟩ hc _ (mem_of_get h)
        omega
    have := lastTermOf_none hnone
    rcases hok with h | ⟨h, _⟩ <;> omega
  obtain ⟨lc, hlc⟩ : ∃ lc, lc = (g.machines c).fields.Server_len - 1 := ⟨_, rfl⟩
  have hlc_mem : lc ∈ (g.machines c).fields.Server_log :=
    hfull ⟨c⟩ hc lc (by omega) (show lc < (g.machines c).fields.Server_len by omega)
  obtain ⟨z, hz⟩ := get_of_mem hlc_mem
  have hzt : z.term = (q).lastLogTerm := by
    rw [hrvc.2, lastTermOf_some (by rw [← hlc]; exact hz)]
  have hzc : z.term < (g.machines c).fields.Server_currentTerm := hcl ⟨c⟩ hc lc z hcst hz
  rcases hok with hgt | ⟨heq, hge⟩
  · -- The Candidate's last term is higher: its last entry was appended in an election `F`
    -- after `x`'s term; `F` was won with `x`, or without it.
    obtain ⟨F, hF, hsF, hFt⟩ := hel ⟨c⟩ hc lc z hz
    refine ⟨F, hF, hsF, by omega, by omega, fun hFx => hcx ?_⟩
    exact hext F hF ⟨c⟩ hc j lc z x hsF hz hFt.symm hFx
  · -- Same last term, and the Candidate's log is at least as long: the entries of that term
    -- the two logs share agree, back to `x`.
    exfalso
    obtain ⟨F, hF, hsF, hFt⟩ := hel ⟨u⟩ hu lu y hy
    have hnot : ¬ lu ∈ (eElected_payload_of F).elog := by
      intro hm
      obtain ⟨w, hw⟩ := get_of_mem hm
      have h1 : (g.machines u).fields.Server_log[lu]? = some w :=
        hext F hF ⟨u⟩ hu lu lu y w hsF hy hFt.symm hw
      have hyw : y = w := Option.some.inj (hy.symm.trans h1)
      have : w.term < (eElected_payload_of F).term := hlow F hF lu w hsF hw
      rw [← hyw] at this
      omega
    have hlu_c : lu ∈ (g.machines c).fields.Server_log :=
      hfull ⟨c⟩ hc lu (by omega) (show lu < (g.machines c).fields.Server_len by omega)
    obtain ⟨w, hw⟩ := get_of_mem hlu_c
    have hwt : w.term = (eElected_payload_of F).term :=
      htb F hF ⟨c⟩ hc lu lc z w hsF hz (by omega) (by omega) (by omega) hnot hw
    have : (g.machines c).fields.Server_log[j]? = (g.machines u).fields.Server_log[j]? :=
      hlm ⟨c⟩ hc ⟨u⟩ hu lu j w y hw hy (by omega) hj0 (by omega)
    exact hcx (this.trans hux)

/-- A Leader that commits its entry `ent` at `k`, acknowledged by the majority `agree` in its
term: every election won in a later term was won with `ent` at `k`. By induction on that
term: a member of `agree` voted in the election, and the elections in between were won with
`ent`, so the voter carried it to the winner. -/
theorem commit_carries (g : GW) (l : MachineRef) (hl : (g.machines l).state = some S.Server_Leader)
    (k : Int) (agree : PSet MachineRef) (ent : tEntry)
    (hag : ∀ x, x ∈ agree → x ∈ servers ∧ x ∈ (g.machines l).fields.Server_matchIndex ∧
      ∀ mi, (g.machines l).fields.Server_matchIndex[x]? = some mi → k ≤ mi)
    (hcard : (agree.card : Int) ≥ (servers.card : Int) / 2 + 1) (hk0 : 0 ≤ k)
    (hent : (g.machines l).fields.Server_log[k]? = some ent)
    (hentT : ent.term = (g.machines l).fields.Server_currentTerm)
    (hma : match_acked g) (hac : ack_correct g) (hak : ack_keys g) (hec : elect_carries g)
    (heq : elected_quorum g) (hev : elected_voters g) :
    ∀ F, is_eElected F → sent F g →
      (g.machines l).fields.Server_currentTerm < (eElected_payload_of F).term →
      (eElected_payload_of F).elog[k]? = some ent := by
  have hlS : is_Server l g := Or.inr hl
  have hlst : stateOf l g = some Server.Leader_st := hl
  -- The acknowledgements of the members of `agree`.
  have hack : ∀ u, u ∈ agree → ∃ a, is_eAppendEntriesReply a ∧ sent a g ∧
      (eAppendEntriesReply_payload_of a).success = true ∧
      (eAppendEntriesReply_payload_of a).follower = u ∧
      (eAppendEntriesReply_payload_of a).term = (g.machines l).fields.Server_currentTerm ∧
      k ≤ (eAppendEntriesReply_payload_of a).matchIndex ∧
      (eAppendEntriesReply_payload_of a).alog[k]? = some ent := by
    intro u hu
    obtain ⟨-, hmem, hge⟩ := hag u hu
    obtain ⟨mi, hmi⟩ := get_of_mem hmem
    obtain ⟨a, ha, hsa, hsucc, hfol, htgt, hterm, hmia⟩ := hma ⟨l⟩ hlS u mi hlst hmi
    have hkm : k ≤ (eAppendEntriesReply_payload_of a).matchIndex := by rw [hmia]; exact hge mi hmi
    have hkin : k ∈ (eAppendEntriesReply_payload_of a).alog := hak a ha k hsa hsucc hk0 hkm
    obtain ⟨x, hx⟩ := get_of_mem hkin
    have hlx : (g.machines l).fields.Server_log[k]? = some x :=
      hac a ha ⟨l⟩ hlS k x hsa hsucc htgt hlst hterm hk0 hkm hx
    have hxe : x = ent := Option.some.inj (hlx.symm.trans hent)
    rw [hxe] at hx
    exact ⟨a, ha, hsa, hsucc, hfol, hterm, hkm, hx⟩
  suffices h : ∀ n : Nat, ∀ F, is_eElected F → sent F g →
      (g.machines l).fields.Server_currentTerm < (eElected_payload_of F).term →
      ((eElected_payload_of F).term - (g.machines l).fields.Server_currentTerm).toNat ≤ n →
      (eElected_payload_of F).elog[k]? = some ent from
    fun F hF hsF hlt => h _ F hF hsF hlt (Nat.le_refl _)
  intro n
  induction n with
  | zero => intro F _ _ hlt hn; omega
  | succ n ih =>
    intro F hF hsF hlt hn
    -- A member of `agree` voted in `F`.
    have hsub1 : ∀ y, agree.mem y = true → servers.mem y = true := fun y hy => (hag y hy).1
    have hsub2 : ∀ y, (eElected_payload_of F).voters.mem y = true → servers.mem y = true :=
      fun y hy => hev F hF y hsF hy
    have hqF := heq F hF hsF
    obtain ⟨u, hu1, hu2⟩ := PSet.quorum_intersect hsub1 hsub2 (by omega)
    obtain ⟨a, ha, hsa, hsucc, hfol, hterm, hkm, hx⟩ := hack u hu1
    apply Classical.byContradiction
    intro hne
    obtain ⟨E', hE', hsE', h1, h2, h3⟩ :=
      hec a ha F hF k ent hsa hsF hsucc (by rw [hfol]; exact hu2) (by omega) hk0 hkm hx
        (by omega) hne
    exact h3 (ih E' hE' hsE' (by omega) (by omega))

/-- What a Leader that commits `ent` at `k` knows of its acknowledgements: each member of
`agree` acknowledged `ent` at `k`, in the Leader's term. -/
theorem commit_acks (g : GW) (l : MachineRef) (hl : (g.machines l).state = some S.Server_Leader)
    (k : Int) (agree : PSet MachineRef) (ent : tEntry)
    (hag : ∀ x, x ∈ agree → x ∈ servers ∧ x ∈ (g.machines l).fields.Server_matchIndex ∧
      ∀ mi, (g.machines l).fields.Server_matchIndex[x]? = some mi → k ≤ mi)
    (hk0 : 0 ≤ k) (hent : (g.machines l).fields.Server_log[k]? = some ent)
    (hma : match_acked g) (hac : ack_correct g) (hak : ack_keys g) :
    ∀ u, u ∈ agree → ∃ a, is_eAppendEntriesReply a ∧ sent a g ∧
      (eAppendEntriesReply_payload_of a).success = true ∧
      (eAppendEntriesReply_payload_of a).follower = u ∧
      (eAppendEntriesReply_payload_of a).term = (g.machines l).fields.Server_currentTerm ∧
      k ≤ (eAppendEntriesReply_payload_of a).matchIndex ∧
      (eAppendEntriesReply_payload_of a).alog[k]? = some ent := by
  have hlS : is_Server l g := Or.inr hl
  have hlst : stateOf l g = some Server.Leader_st := hl
  intro u hu
  obtain ⟨-, hmem, hge⟩ := hag u hu
  obtain ⟨mi, hmi⟩ := get_of_mem hmem
  obtain ⟨a, ha, hsa, hsucc, hfol, htgt, hterm, hmia⟩ := hma ⟨l⟩ hlS u mi hlst hmi
  have hkm : k ≤ (eAppendEntriesReply_payload_of a).matchIndex := by rw [hmia]; exact hge mi hmi
  have hkin : k ∈ (eAppendEntriesReply_payload_of a).alog := hak a ha k hsa hsucc hk0 hkm
  obtain ⟨x, hx⟩ := get_of_mem hkin
  have hlx : (g.machines l).fields.Server_log[k]? = some x :=
    hac a ha ⟨l⟩ hlS k x hsa hsucc htgt hlst hterm hk0 hkm hx
  have hxe : x = ent := Option.some.inj (hlx.symm.trans hent)
  rw [hxe] at hx
  exact ⟨a, ha, hsa, hsucc, hfol, hterm, hkm, hx⟩

/-- A Candidate that counts the vote `pl` and completes a majority has every committed entry
of an earlier term: a member of its majority acknowledged the entry and voted for it, and every
election in between was won with the entry. -/
theorem elect_complete (g : GW) (i : Nat) (src dst : MachineRef) (pl : tRequestVoteReply)
    (hq : quorum_intersection g) (hvs : votes_in_servers g) (hrvr : rvr_routing g)
    (heq : elected_quorum g) (hev : elected_voters g) (heo : elected_owner g)
    (hed : elected_disjoint g) (hen : elected_not_candidate g)
    (hcq : commit_quorum g) (hca : commit_agree g) (hcc : commit_card g) (hct : commit_term g)
    (hvr : votes_from_reply g) (hvc : vote_carries g) (hcie : committed_in_elections g)
    (hlog : g.log i = some { src := src, dst := dst, ev := E.eRequestVoteReply pl })
    (hst : (g.machines dst).state = some S.Server_Candidate)
    (hterm : pl.term = (g.machines dst).fields.Server_currentTerm)
    (hgr : pl.granted = true)
    (hcard : (((g.machines dst).fields.Server_votesGranted.add pl.voter).card : Int) ≥
      (servers.card : Int) / 2 + 1)
    (C : Msg E) (hC : is_eCommitted C) (hsC : sent C g)
    (hlt : (eCommitted_payload_of C).term < (g.machines dst).fields.Server_currentTerm) :
    (g.machines dst).fields.Server_log[(eCommitted_payload_of C).index]? =
      some (eCommitted_payload_of C).ent := by
  have hdst : is_Server dst g := Or.inl (Or.inr hst)
  have hstate : stateOf dst g = some Server.Candidate_st := hst
  let r : Msg E := ⟨i, src, dst, E.eRequestVoteReply pl⟩
  have hr : is_eRequestVoteReply r := ⟨pl, rfl⟩
  have hsr : sent r g := hlog
  have hvoter : pl.voter ∈ servers := (hrvr r hr hsr).2
  obtain ⟨hctm, hci⟩ := hct C hC hsC
  -- A voter `u` of the majority is in the commit's majority, and voted for `dst` with `r'`.
  obtain ⟨u, r', hr', hsr', hgr', hvo', htg', htm', hu⟩ : ∃ u r', is_eRequestVoteReply r' ∧
      sent r' g ∧ (eRequestVoteReply_payload_of r').granted = true ∧
      (eRequestVoteReply_payload_of r').voter = u ∧ r'.target = dst ∧
      (eRequestVoteReply_payload_of r').term = (g.machines dst).fields.Server_currentTerm ∧
      u ∈ (eCommitted_payload_of C).agree := by
    rcases hq _ _ pl.voter (hvs ⟨dst⟩ hdst) hvoter (fun v => hca C hC v hsC) hcard
        (hcc C hC hsC) with hmem | ⟨a, ha1, ha2⟩
    · exact ⟨pl.voter, r, hr, hsr, hgr, rfl, rfl, hterm, hmem⟩
    · obtain ⟨r', hr', hsr', hgr', hvo', htg', htm'⟩ := hvr ⟨dst⟩ hdst a (Or.inl hstate) ha1
      exact ⟨a, r', hr', hsr', hgr', hvo', htg', htm', ha2⟩
  obtain ⟨a, ha, hsa, hsucc, hfol, hat, hidx, hx⟩ := hcq C hC u hsC hu
  apply Classical.byContradiction
  intro hne
  obtain ⟨F, hF, hsF, h1, h2, h3⟩ :=
    hvc a ha r' hr' ⟨dst⟩ hdst (eCommitted_payload_of C).index (eCommitted_payload_of C).ent
      hsa hsr' hsucc hgr' (hvo'.trans hfol.symm) (by omega) htg' htm' hstate hci hidx hx
      (by omega) hne
  by_cases hFT : (eElected_payload_of F).term = (g.machines dst).fields.Server_currentTerm
  · exact no_record_at_quorum g i src dst pl hq hvs hrvr heq hev heo hed hen hlog hst hterm hgr
      hcard F hF hsF hFT
  · exact h3 (hcie C hC F hF hsC hsF (by omega))

/-- A Follower `f` that drops its last entry on a conflict with `m` (an entry of `m`'s term at
`m`'s index differs), where `f` holds an entry `x` of a term `T ≤ m.term` at `j`, not before
`m`'s index: the election of `m`'s term came after `T` and was won without `x` at `j`. -/
theorem truncate_lacks (g : GW) (i : Nat) (src f : MachineRef) (m : tAppendEntries)
    (hlog : g.log i = some { src := src, dst := f, ev := E.eAppendEntries m })
    (hrec : ae_record g) (hext : ext g) (htb : tblock g) (hae : ae_elog g)
    (haet : ae_elog_tail g) (helm : elog_match g) (hf : is_Server f g)
    (hent : m.hasEntry = true)
    (z : tEntry) (hz : (g.machines f).fields.Server_log[m.prevLogIndex + 1]? = some z)
    (hconf : z.term ≠ m.ent.term)
    (j : Int) (x : tEntry) (hjx : (g.machines f).fields.Server_log[j]? = some x)
    (hj : m.prevLogIndex + 1 ≤ j) (hidx0 : 0 ≤ m.prevLogIndex + 1)
    (T : Int) (hxT : x.term = T) (hTm : T ≤ m.term) :
    ∃ F, is_eElected F ∧ sent F g ∧ T < (eElected_payload_of F).term ∧
      (eElected_payload_of F).term = m.term ∧ (eElected_payload_of F).elog[j]? ≠ some x := by
  let mm : Msg E := ⟨i, src, f, E.eAppendEntries m⟩
  have hmm : is_eAppendEntries mm := ⟨m, rfl⟩
  have hsm : sent mm g := hlog
  obtain ⟨F, hF, hsF, hFt⟩ := hrec mm hmm hsm
  have hFt' : (eElected_payload_of F).term = m.term := hFt
  refine ⟨F, hF, hsF, ?_, hFt', ?_⟩
  · -- An entry of `m`'s own term at `j` would agree with `m` at its index.
    apply Classical.byContradiction
    intro hle
    have hT : x.term = (eElected_payload_of F).term := by omega
    by_cases hin : m.prevLogIndex + 1 ∈ (eElected_payload_of F).elog
    · obtain ⟨w, hw⟩ := get_of_mem hin
      have h1 : (g.machines f).fields.Server_log[m.prevLogIndex + 1]? = some w :=
        hext F hF ⟨f⟩ hf (m.prevLogIndex + 1) j x w hsF hjx hT hw
      have h2 : w = m.ent := hae mm hmm F hF w hsm hsF hent hFt hw
      rw [hz] at h1
      have : z = w := Option.some.inj h1
      exact hconf (by rw [this, h2])
    · have h1 : z.term = (eElected_payload_of F).term :=
        htb F hF ⟨f⟩ hf (m.prevLogIndex + 1) j x z hsF hjx hT hidx0 hj hin hz
      have h2 : m.ent.term = m.term := haet mm hmm F hF hsm hsF hent hFt hin
      exact hconf (by omega)
  · -- An election log with `x` at `j` would agree with `f` back to `m`'s index.
    intro hFx
    have h1 : (eElected_payload_of F).elog[m.prevLogIndex + 1]? =
        (g.machines f).fields.Server_log[m.prevLogIndex + 1]? :=
      helm F hF ⟨f⟩ hf j (m.prevLogIndex + 1) x x hsF hFx hjx rfl hidx0 hj
    rw [hz] at h1
    have h2 : z = m.ent := hae mm hmm F hF z hsm hsF hent hFt h1
    exact hconf (by rw [h2])

end Raft

namespace Raft
open PLean Std.WP

/-! ## Election logs, and the entries a step adds or sends

A log with an entry of a term extends the log its leader was elected with (`ext`), which holds
only entries of earlier terms (`elog_lower`). The lemmas below are what the steps that append or
send an entry need of this. -/

/-- An election log's entries come before every entry of its term in a log. -/
theorem elog_before (g : GW) (hext : ext g) (hlow : elog_lower g) (hmono : log_mono g)
    (D : Msg E) (hD : is_eElected D) (hsD : sent D g) (n : MachineRef) (hn : is_Server n g)
    (k j : Int) (x y : tEntry) (hx : (g.machines n).fields.Server_log[j]? = some x)
    (hxt : x.term = (eElected_payload_of D).term)
    (hy : (eElected_payload_of D).elog[k]? = some y) : k < j := by
  have h1 : (g.machines n).fields.Server_log[k]? = some y := hext D hD ⟨n⟩ hn k j x y hsD hx hxt hy
  have h2 : y.term < (eElected_payload_of D).term := hlow D hD k y hsD hy
  apply Classical.byContradiction
  intro hkj
  have : x.term ≤ y.term := hmono ⟨n⟩ hn j k x y hx h1 (by omega)
  omega

/-- A Follower `f` that appends the entry of `m` after the entry `m` checked: the election log
of the entry's term is in `f`'s log before it. -/
theorem append_ext (g : GW) (i : Nat) (src f : MachineRef) (m : tAppendEntries)
    (hlog : g.log i = some { src := src, dst := f, ev := E.eAppendEntries m })
    (hae : ae_ext g) (haep : ae_ext_prev g) (haet : ae_ext_tail g) (helm : elog_match g)
    (hext : ext g) (hnn : elog_nonneg g) (hf : is_Server f g) (hent : m.hasEntry = true)
    (hprev : ∀ q, (g.machines f).fields.Server_log[m.prevLogIndex]? = some q →
      q.term = m.prevLogTerm)
    (hprev_in : 0 ≤ m.prevLogIndex → m.prevLogIndex ∈ (g.machines f).fields.Server_log)
    (D : Msg E) (hD : is_eElected D) (hsD : sent D g)
    (hDt : (eElected_payload_of D).term = m.ent.term)
    (k : Int) (y : tEntry) (hy : (eElected_payload_of D).elog[k]? = some y) :
    k ≤ m.prevLogIndex ∧ (g.machines f).fields.Server_log[k]? = some y := by
  let mm : Msg E := ⟨i, src, f, E.eAppendEntries m⟩
  have hmm : is_eAppendEntries mm := ⟨m, rfl⟩
  have hsm : sent mm g := hlog
  have hk0 : 0 ≤ k := hnn D hD k hsD (mem_of_get hy)
  have hkp : k ≤ m.prevLogIndex := hae mm hmm D hD k hsm hsD hent hDt (mem_of_get hy)
  refine ⟨hkp, ?_⟩
  have hp0 : 0 ≤ m.prevLogIndex := by omega
  obtain ⟨q, hq⟩ := get_of_mem (hprev_in hp0)
  have hqt := hprev q hq
  by_cases hpin : m.prevLogIndex ∈ (eElected_payload_of D).elog
  · obtain ⟨p, hp⟩ := get_of_mem hpin
    have hpt : p.term = m.prevLogTerm := haep mm hmm D hD p hsm hsD hent hDt hp
    have h1 : (eElected_payload_of D).elog[k]? = (g.machines f).fields.Server_log[k]? :=
      helm D hD ⟨f⟩ hf m.prevLogIndex k p q hsD hp hq (by omega) hk0 hkp
    rw [← h1]
    exact hy
  · have ht : m.prevLogTerm = m.ent.term := haet mm hmm D hD hsm hsD hent hDt hp0 hpin
    exact hext D hD ⟨f⟩ hf k m.prevLogIndex q y hsD hq (by omega) hy

/-- An election log with an entry of the term of `m`'s entry at `m`'s index has `m`'s entry
there, and agrees with a Follower that checked `m`'s previous entry, up to it. -/
theorem append_match (g : GW) (i : Nat) (src f : MachineRef) (m : tAppendEntries)
    (hlog : g.log i = some { src := src, dst := f, ev := E.eAppendEntries m })
    (haem : ae_matching_elog g) (haemp : ae_matching_elog_prev g) (helm : elog_match g)
    (hek : elog_keys g) (hf : is_Server f g) (hent : m.hasEntry = true)
    (hprev : ∀ q, (g.machines f).fields.Server_log[m.prevLogIndex]? = some q →
      q.term = m.prevLogTerm)
    (hprev_in : 0 ≤ m.prevLogIndex → m.prevLogIndex ∈ (g.machines f).fields.Server_log)
    (D : Msg E) (hD : is_eElected D) (hsD : sent D g) (x : tEntry)
    (hx : (eElected_payload_of D).elog[m.prevLogIndex + 1]? = some x)
    (hxt : x.term = m.ent.term) :
    x = m.ent ∧ ∀ j, 0 ≤ j → j ≤ m.prevLogIndex →
      (eElected_payload_of D).elog[j]? = (g.machines f).fields.Server_log[j]? := by
  let mm : Msg E := ⟨i, src, f, E.eAppendEntries m⟩
  have hmm : is_eAppendEntries mm := ⟨m, rfl⟩
  have hsm : sent mm g := hlog
  refine ⟨haem mm hmm D hD x hsm hsD hent hx hxt, fun j hj0 hjp => ?_⟩
  have hpin : m.prevLogIndex ∈ (eElected_payload_of D).elog :=
    hek D hD (m.prevLogIndex + 1) m.prevLogIndex hsD (mem_of_get hx) (by omega) (by omega)
  obtain ⟨p, hp⟩ := get_of_mem hpin
  have hpt : p.term = m.prevLogTerm := haemp mm hmm D hD x p hsm hsD hent hx hxt hp
  obtain ⟨q, hq⟩ := get_of_mem (hprev_in (by omega))
  have hqt := hprev q hq
  exact helm D hD ⟨f⟩ hf m.prevLogIndex j p q hsD hp hq (by omega) hj0 hjp

/-- A Leader `l` that sends its entry `ent` at `ni`: the election log of `ent`'s term ends
before `ni`, and an election log with an entry of that term at `ni` agrees with `l` before. -/
theorem send_ext (g : GW) (l : MachineRef) (hl : is_Server l g) (hext : ext g)
    (hlow : elog_lower g) (hek : elog_keys g) (hnn : elog_nonneg g) (helm : elog_match g)
    (ni : Int) (hni : 0 ≤ ni) (ent : tEntry)
    (hent : (g.machines l).fields.Server_log[ni]? = some ent) :
    (∀ D, is_eElected D → sent D g → (eElected_payload_of D).term = ent.term →
      ∀ k, k ∈ (eElected_payload_of D).elog → k ≤ ni - 1) ∧
    (∀ D, is_eElected D → sent D g → ∀ e p q : tEntry,
      (eElected_payload_of D).elog[ni]? = some e → e.term = ent.term →
      (eElected_payload_of D).elog[ni - 1]? = some p →
      (g.machines l).fields.Server_log[ni - 1]? = some q → p.term = q.term) := by
  refine ⟨fun D hD hsD hDt k hk => ?_, fun D hD hsD e p q he het hp hq => ?_⟩
  · apply Classical.byContradiction
    intro hkn
    have hin : ni ∈ (eElected_payload_of D).elog := hek D hD k ni hsD hk hni (by omega)
    obtain ⟨w, hw⟩ := get_of_mem hin
    have h1 : (g.machines l).fields.Server_log[ni]? = some w :=
      hext D hD ⟨l⟩ hl ni ni ent w hsD hent hDt.symm hw
    have hwe : w = ent := Option.some.inj (h1.symm.trans hent)
    have h2 : w.term < (eElected_payload_of D).term := hlow D hD ni w hsD hw
    rw [hwe] at h2
    omega
  · have hni1 : 0 ≤ ni - 1 := hnn D hD (ni - 1) hsD (mem_of_get hp)
    have h1 : (eElected_payload_of D).elog[ni - 1]? = (g.machines l).fields.Server_log[ni - 1]? :=
      helm D hD ⟨l⟩ hl ni (ni - 1) e ent hsD he hent het hni1 (by omega)
    rw [hp, hq] at h1
    rw [Option.some.inj h1]

end Raft
