/-
Raft: the lemma `extension` across a Leader's `eHeartbeatTimeout` step, by a frame transfer.

The step changes no machine and sends one `eAppendEntries`, an entry of the Leader's log with the
entry before it. Left to the solvers with the lemma's thirteen invariants, the obligation takes
hours; instead `pverify_auto` proves only what the step changes (`HFrame`), and `hb_transfer`
carries the invariants over.
-/
import Examples.Raft.Lemmas

namespace Raft
open PLean Std.WP

/-- What an `eAppendEntries` that Leader `l` sends says of `l`'s log: its entry is `l`'s at its
index, and its previous term is that of `l`'s entry before. -/
def NewAE (g : GW) (l : MachineRef) (b : tAppendEntries) : Prop :=
  b.term = (g.machines l).fields.Server_currentTerm ∧ 0 ≤ b.prevLogIndex + 1 ∧
  (0 ≤ b.prevLogIndex → b.prevLogIndex ∈ (g.machines l).fields.Server_log) ∧
  (∀ q, (g.machines l).fields.Server_log[b.prevLogIndex]? = some q → b.prevLogTerm = q.term) ∧
  (b.hasEntry = true → (g.machines l).fields.Server_log[b.prevLogIndex + 1]? = some b.ent)

/-- What a Leader `l`'s `eHeartbeatTimeout` step changes: no machine, and the log by messages of
which no `eElected` and only `NewAE` `eAppendEntries`. -/
def HFrame (g g' : GW) (l : MachineRef) : Prop :=
  (∀ r, g'.machines r = g.machines r) ∧
  (∀ m : Msg E, sent m g → sent m g') ∧
  (∀ m : Msg E, is_eElected m → sent m g' → sent m g) ∧
  (∀ m : Msg E, is_eAppendEntries m → sent m g' →
    sent m g ∨ NewAE g l (eAppendEntries_payload_of m))

/-- `extension` carries over a step that changes only what `HFrame` allows, by the Leader `l`. -/
theorem hb_transfer (g g' : GW) (l : MachineRef) (hl : (g.machines l).state = some S.Server_Leader)
    (hx : extension g) (hle : leader_elected g) (heu : elected_unique g) (hek : elog_keys g)
    (hlow : elog_lower g) (hnn : elog_nonneg g) (hfr : HFrame g g' l) : extension g' := by
  obtain ⟨hm, hkeep, hel, hae⟩ := hfr
  obtain ⟨hext, htb, helm, hlext, hltail, hrec, haelog, haet, haex, haexp, haext, haem, haemp⟩ := hx
  have hS : ∀ r, stateOf r g' = stateOf r g := fun r => by simp only [stateOf, hm r]
  have hK : ∀ r, is_Server r g' → is_Server r g := fun r h => by
    simp only [is_Server, hm r] at h ⊢; exact h
  have hlS : is_Server l g := Or.inr hl
  have hlst : stateOf l g = some Server.Leader_st := hl
  obtain ⟨El, hEl, hsEl, hElt, hEll⟩ := hle ⟨l⟩ hlS hlst
  have hEl_eq : ∀ D, is_eElected D → sent D g →
      (eElected_payload_of D).term = (g.machines l).fields.Server_currentTerm → D = El :=
    fun D hD hsD ht => heu D hD El hEl hsD hsEl (ht.trans hElt.symm)
  -- the facts of `send_ext` for the new message
  have hsend := fun (b : tAppendEntries) (hn : NewAE g l b) (hent : b.hasEntry = true) =>
    send_ext g l hlS hext hlow hek hnn helm (b.prevLogIndex + 1) hn.2.1 b.ent (hn.2.2.2.2 hent)
  refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
  · -- ext
    intro D hD n hn i j x y hsD hx hxt hy
    rw [hm n.ref] at hx ⊢
    exact hext D hD n (hK _ hn) i j x y (hel D hD hsD) hx hxt hy
  · -- tblock
    intro D hD n hn i j x y hsD hx hxt hi0 hij hni hy
    rw [hm n.ref] at hx hy
    exact htb D hD n (hK _ hn) i j x y (hel D hD hsD) hx hxt hi0 hij hni hy
  · -- elog_match
    intro D hD n hn i j x y hsD hx hy hxy hj0 hji
    rw [hm n.ref] at hy ⊢
    exact helm D hD n (hK _ hn) i j x y (hel D hD hsD) hx hy hxy hj0 hji
  · -- leader_extends
    intro D hD n hn j x hsD hst hDl hDt hx
    rw [hS] at hst
    rw [hm n.ref] at hDt ⊢
    exact hlext D hD n (hK _ hn) j x (hel D hD hsD) hst hDl hDt hx
  · -- leader_tail
    intro D hD n hn j x hsD hst hDl hDt hx hj
    rw [hS] at hst
    rw [hm n.ref] at hDt hx ⊢
    exact hltail D hD n (hK _ hn) j x (hel D hD hsD) hst hDl hDt hx hj
  · -- ae_record
    intro mm hmm hsm
    rcases hae mm hmm hsm with hold | hnew
    · obtain ⟨E1, hE1, hsE1, ht⟩ := hrec mm hmm hold
      exact ⟨E1, hE1, hkeep E1 hsE1, ht⟩
    · exact ⟨El, hEl, hkeep El hsEl, by rw [hElt, hnew.1]⟩
  · -- ae_elog
    intro mm hmm D hD x hsm hsD hent hDt hx
    have hsD' := hel D hD hsD
    rcases hae mm hmm hsm with hold | hnew
    · exact haelog mm hmm D hD x hold hsD' hent hDt hx
    · have hDe : D = El := hEl_eq D hD hsD' (hDt.trans hnew.1)
      rw [hDe] at hx
      have h1 : (g.machines l).fields.Server_log[(eAppendEntries_payload_of mm).prevLogIndex + 1]? =
          some x := hlext El hEl ⟨l⟩ hlS _ x hsEl hlst hEll hElt hx
      rw [hnew.2.2.2.2 hent] at h1
      exact (Option.some.inj h1).symm
  · -- ae_elog_tail
    intro mm hmm D hD hsm hsD hent hDt hni
    have hsD' := hel D hD hsD
    rcases hae mm hmm hsm with hold | hnew
    · exact haet mm hmm D hD hold hsD' hent hDt hni
    · have hDe : D = El := hEl_eq D hD hsD' (hDt.trans hnew.1)
      rw [hDe] at hni
      have h1 : (eAppendEntries_payload_of mm).ent.term = (g.machines l).fields.Server_currentTerm :=
        hltail El hEl ⟨l⟩ hlS _ _ hsEl hlst hEll hElt (hnew.2.2.2.2 hent) hni
      rw [h1, hnew.1]
  · -- ae_ext
    intro mm hmm D hD k hsm hsD hent hDt hk
    have hsD' := hel D hD hsD
    rcases hae mm hmm hsm with hold | hnew
    · exact haex mm hmm D hD k hold hsD' hent hDt hk
    · have := (hsend _ hnew hent).1 D hD hsD' hDt k hk
      omega
  · -- ae_ext_prev
    intro mm hmm D hD p hsm hsD hent hDt hp
    have hsD' := hel D hD hsD
    rcases hae mm hmm hsm with hold | hnew
    · exact haexp mm hmm D hD p hold hsD' hent hDt hp
    · have h1 : (g.machines l).fields.Server_log[(eAppendEntries_payload_of mm).prevLogIndex]? =
          some p := hext D hD ⟨l⟩ hlS _ _ _ p hsD' (hnew.2.2.2.2 hent) hDt.symm hp
      exact (hnew.2.2.2.1 p h1).symm
  · -- ae_ext_tail
    intro mm hmm D hD hsm hsD hent hDt hp0 hpn
    have hsD' := hel D hD hsD
    rcases hae mm hmm hsm with hold | hnew
    · exact haext mm hmm D hD hold hsD' hent hDt hp0 hpn
    · obtain ⟨q, hq⟩ := get_of_mem (hnew.2.2.1 hp0)
      have h1 : q.term = (eElected_payload_of D).term :=
        htb D hD ⟨l⟩ hlS _ _ _ q hsD' (hnew.2.2.2.2 hent) hDt.symm hp0 (by omega) hpn hq
      rw [hnew.2.2.2.1 q hq, h1, hDt]
  · -- ae_matching_elog
    intro mm hmm D hD e hsm hsD hent he het
    have hsD' := hel D hD hsD
    rcases hae mm hmm hsm with hold | hnew
    · exact haem mm hmm D hD e hold hsD' hent he het
    · have h1 : (eElected_payload_of D).elog[(eAppendEntries_payload_of mm).prevLogIndex + 1]? =
          (g.machines l).fields.Server_log[(eAppendEntries_payload_of mm).prevLogIndex + 1]? :=
        helm D hD ⟨l⟩ hlS _ _ e _ hsD' he (hnew.2.2.2.2 hent) het hnew.2.1 (Int.le_refl _)
      rw [he, hnew.2.2.2.2 hent] at h1
      exact Option.some.inj h1
  · -- ae_matching_elog_prev
    intro mm hmm D hD e p hsm hsD hent he het hp
    have hsD' := hel D hD hsD
    rcases hae mm hmm hsm with hold | hnew
    · exact haemp mm hmm D hD e p hold hsD' hent he het hp
    · have hp0 : 0 ≤ (eAppendEntries_payload_of mm).prevLogIndex := hnn D hD _ hsD' (mem_of_get hp)
      obtain ⟨q, hq⟩ := get_of_mem (hnew.2.2.1 hp0)
      have hidx : (eAppendEntries_payload_of mm).prevLogIndex + 1 - 1 =
          (eAppendEntries_payload_of mm).prevLogIndex := by omega
      have h1 := (hsend _ hnew hent).2 D hD hsD' e p q he het (by rw [hidx]; exact hp)
        (by rw [hidx]; exact hq)
      rw [h1, hnew.2.2.2.1 q hq]

end Raft
