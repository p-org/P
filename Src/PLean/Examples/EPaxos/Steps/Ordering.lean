/-
EPaxos*: the obligations of the lemma `ordering` (Invariant 8), each with the premises it needs.
-/
import Examples.EPaxos.Basics

namespace EPaxos
open PLean Std.WP

/-! ## Invariant 8

A replica that pre-accepts a command takes among its dependencies every command it
pre-accepted before whose initial payload conflicts. -/

theorem conflicts_comm (a b : Int) : conflicts a b = conflicts b a := by
  simp only [conflicts]
  by_cases ha : a = 0 <;> by_cases hb : b = 0 <;> by_cases ha1 : a = 1 <;>
    by_cases hb1 : b = 1 <;> simp [ha, hb, ha1, hb1, Bool.or_comm]

/-- A command a replica pre-accepted, whose initial payload conflicts with `c`, is among the
commands of its records that conflict with `c`: its record has the initial payload or `Nop`. -/
theorem known_conflict (g : GW) (hrec : records g) (hval : values g) (hvo : voters g)
    (x : MachineRef) (hx : is_Replica x g) (e : Msg E) (he : is_ePreAcceptOK e) (hs : sent e g)
    (hsnd : (ePreAcceptOK_payload_of e).sender = x) (l1 : MachineRef) (hl1 : is_Replica l1 g)
    (f1 : tPa)
    (hf1 : (g.machines l1).fields.Replica_pa.get (ePreAcceptOK_payload_of e).cid = some f1)
    (c : Int) (hc : conflicts f1.cmd c = true ∨ conflicts c f1.cmd = true) :
    (ePreAcceptOK_payload_of e).cid ∈ conflictIds (g.machines x).fields.Replica_st c := by
  have hc' : conflicts f1.cmd c = true := by
    rcases hc with h | h
    · exact h
    · rw [conflicts_comm]; exact h
  obtain ⟨rec, hr⟩ := get_of_mem (voters.preok_known hvo e he ⟨x⟩ hx hs hsnd)
  obtain ⟨hni, -⟩ := voters.preok_recorded hvo e he ⟨x⟩ hx rec hs hsnd hr
  have h0 := records.rec_seen hrec ⟨x⟩ hx _ rec hr hni
  refine conflictIds_mem _ c _ rec hr ?_
  by_cases h1 : rec.cmd = 1
  · have hc0 : c ≠ 0 := by
      intro h; rw [h] at hc'; simp [conflicts] at hc'
    rw [h1]; simp [conflicts, hc0]
  · rw [values.rec_cvalue hval ⟨x⟩ hx ⟨l1⟩ hl1 _ rec f1 hr hf1 h0 h1]; exact hc'

/-- No reply names a command that is not submitted yet. -/
theorem fresh_no_reply (g : GW) (hc : config g) (hsd : senders g) (hini : inits g)
    (hvo : voters g) (dst : MachineRef) (hdst : is_Replica dst g) (n : Int)
    (hfresh : ¬ ({ rep := dst, num := n } : tId) ∈ (g.machines dst).fields.Replica_pa)
    (e : Msg E) (he : is_ePreAcceptOK e) (hs : sent e g) :
    (ePreAcceptOK_payload_of e).cid ≠ { rep := dst, num := n } := by
  intro hcid
  have hx : is_Replica (ePreAcceptOK_payload_of e).sender g :=
    (config.replicas_kind hc _).mp (senders.preacceptok_from hsd e he hs)
  obtain ⟨rec, hr⟩ := get_of_mem (voters.preok_known hvo e he ⟨_⟩ hx hs rfl)
  obtain ⟨-, hi⟩ := voters.preok_recorded hvo e he ⟨_⟩ hx rec hs rfl hr
  rw [hcid] at hr
  exact hfresh (inits.init_sub hini ⟨_⟩ hx ⟨dst⟩ hdst _ rec hr hi rfl)


/-- Invariant 8 after a replica `dst` answers a `PreAccept` with the dependencies `d`: the
shape the obligation leaves. `hord` is the invariant before the step, and `k1` says that
`d` has every command `dst` pre-accepted whose initial payload conflicts with the new one. -/
theorem order_after_preaccept (g : GW) (dst snd : MachineRef) (c : tId) (d : PSet tId)
    (hord : ∀ (id src target : Nat) (b : tPreAcceptOK) (id_1 src_1 target_1 : Nat)
      (b_1 : tPreAcceptOK) (r : Nat), (g.machines r).state = some S.Replica_Run →
      ∀ (r_1 : Nat), (g.machines r_1).state = some S.Replica_Run → ∀ (f1 f2 : tPa),
      g.log id = some { src := src, dst := target, ev := E.ePreAcceptOK b } →
      g.log id_1 = some { src := src_1, dst := target_1, ev := E.ePreAcceptOK b_1 } →
      b.sender = b_1.sender → (g.machines r).fields.Replica_pa.get b.cid = some f1 →
      (g.machines r_1).fields.Replica_pa.get b_1.cid = some f2 →
      conflicts f1.cmd f2.cmd = true → ¬b.cid = b_1.cid → ¬b_1.deps.mem b.cid = true →
      b.deps.mem b_1.cid = true)
    (k1 : ∀ (id src target : Nat) (b : tPreAcceptOK),
      g.log id = some { src := src, dst := target, ev := E.ePreAcceptOK b } → b.sender = dst →
      ∀ (l1 l2 : Nat) (f1 f2 : tPa), (g.machines l1).state = some S.Replica_Run →
      (g.machines l2).state = some S.Replica_Run →
      (g.machines l1).fields.Replica_pa.get b.cid = some f1 →
      (g.machines l2).fields.Replica_pa.get c = some f2 →
      conflicts f1.cmd f2.cmd = true ∨ conflicts f2.cmd f1.cmd = true → d.mem b.cid = true)
    {id1 src1 tgt1 id2 src2 tgt2 : Nat} {w1 w2 : tPreAcceptOK} {r1 r2 : MachineRef} {f1 f2 : tPa}
    (hconf : conflicts f1.cmd f2.cmd = true)
    (hpa1 : (if r1 = dst then (g.machines dst).fields.Replica_pa.get w1.cid
      else (g.machines r1).fields.Replica_pa.get w1.cid) = some f1)
    (hpa2 : (if r2 = dst then (g.machines dst).fields.Replica_pa.get w2.cid
      else (g.machines r2).fields.Replica_pa.get w2.cid) = some f2)
    (hsnd : w1.sender = w2.sender) (hne : ¬w1.cid = w2.cid) (hnm : ¬w2.deps.mem w1.cid = true)
    (hs1 : (if r1 = dst then (g.machines dst).state else (g.machines r1).state) =
      some S.Replica_Run)
    (hs2 : (if r2 = dst then (g.machines dst).state else (g.machines r2).state) =
      some S.Replica_Run)
    (hm1 : (if g.clock ≤ id1 ∧ id1 < g.clock + 1 then
        if id1 = g.clock then
          some { src := dst, dst := snd,
                 ev := E.ePreAcceptOK { sender := dst, cid := c, deps := d } }
        else none
      else g.log id1) = some { src := src1, dst := tgt1, ev := E.ePreAcceptOK w1 })
    (hm2 : (if g.clock ≤ id2 ∧ id2 < g.clock + 1 then
        if id2 = g.clock then
          some { src := dst, dst := snd,
                 ev := E.ePreAcceptOK { sender := dst, cid := c, deps := d } }
        else none
      else g.log id2) = some { src := src2, dst := tgt2, ev := E.ePreAcceptOK w2 }) :
    w1.deps.mem w2.cid = true := by
  have hp1 : (g.machines r1).fields.Replica_pa.get w1.cid = some f1 := by
    by_cases h : r1 = dst
    · subst h; simpa using hpa1
    · simpa [h] using hpa1
  have hp2 : (g.machines r2).fields.Replica_pa.get w2.cid = some f2 := by
    by_cases h : r2 = dst
    · subst h; simpa using hpa2
    · simpa [h] using hpa2
  have hr1 : (g.machines r1).state = some S.Replica_Run := by
    by_cases h : r1 = dst
    · subst h; simpa using hs1
    · simpa [h] using hs1
  have hr2 : (g.machines r2).state = some S.Replica_Run := by
    by_cases h : r2 = dst
    · subst h; simpa using hs2
    · simpa [h] using hs2
  -- a message is the new reply, or an earlier one
  have split : ∀ (id src tgt : Nat) (w : tPreAcceptOK),
      (if g.clock ≤ id ∧ id < g.clock + 1 then
        if id = g.clock then
          some { src := dst, dst := snd,
                 ev := E.ePreAcceptOK { sender := dst, cid := c, deps := d } }
        else none
      else g.log id) = some { src := src, dst := tgt, ev := E.ePreAcceptOK w } →
      w = { sender := dst, cid := c, deps := d } ∨
        g.log id = some { src := src, dst := tgt, ev := E.ePreAcceptOK w } := by
    intro id src tgt w h
    by_cases hin : g.clock ≤ id ∧ id < g.clock + 1
    · rw [if_pos' hin] at h
      by_cases hid : id = g.clock
      · rw [if_pos' hid] at h
        injection h with h
        injection h with _ _ h
        injection h with h
        exact Or.inl h.symm
      · rw [if_neg' hid] at h; cases h
    · rw [if_neg' hin] at h; exact Or.inr h
  rcases split id1 src1 tgt1 w1 hm1 with h1 | h1 <;> rcases split id2 src2 tgt2 w2 hm2 with h2 | h2
  · subst h1; subst h2; exact absurd rfl hne
  · -- the new reply first: `d` has the earlier command
    subst h1
    exact k1 id2 src2 tgt2 w2 h2 hsnd.symm r2 r1 f2 f1 hr2 hr1 hp2 hp1 (Or.inr hconf)
  · -- the earlier reply first: `d` has its command, against `hnm`
    subst h2
    exact absurd (k1 id1 src1 tgt1 w1 h1 hsnd r1 r2 f1 f2 hr1 hr2 hp1 hp2 (Or.inl hconf)) hnm
  · exact hord id1 src1 tgt1 w1 id2 src2 tgt2 w2 r1 hr1 r2 hr2 f1 f2 h1 h2 hsnd hp1 hp2 hconf hne hnm

ordering_frame ePreAcceptOK eAccept eAcceptOK eCommit eRecover eRecoverOK eValidate eValidateOK
  eWaiting eDecidePreAccept eDecideAccept eStartRecover eDecideRecover eDecideValidate
  eWaitCommitted eWaitClear eWaitWaiting eWaitLate

ordering_step eSubmit =>
  have k3 : ¬ ({ rep := dst, num := (g.machines dst).fields.Replica_next } : tId) ∈
        (g.machines dst).fields.Replica_pa →
      (∀ (e : Msg E), is_ePreAcceptOK e → sent e g → (ePreAcceptOK_payload_of e).cid ≠
        { rep := dst, num := (g.machines dst).fields.Replica_next }) ∧
      (∀ (l : MachineRef), is_Replica l g →
        ¬ ({ rep := dst, num := (g.machines dst).fields.Replica_next } : tId) ∈
          (g.machines l).fields.Replica_pa) := by
    intro hfresh
    refine ⟨fun e he hs => fresh_no_reply g h_config h_senders h_inits h_voters dst hst _ hfresh e he hs, ?_⟩
    intro l hl hm
    have := owners.pa_owner h_owners ⟨l⟩ hl _ hm
    have hld : l = dst := this
    rw [hld] at hm
    exact hfresh hm
  have k4 : ∀ (e : Msg E), is_ePreAcceptOK e → sent e g →
      (ePreAcceptOK_payload_of e).sender = dst → ∀ (l1 : MachineRef) (f1 : tPa),
      is_Replica l1 g →
      (g.machines l1).fields.Replica_pa.get (ePreAcceptOK_payload_of e).cid = some f1 →
      (conflicts f1.cmd pl = true ∨ conflicts pl f1.cmd = true) →
      (ePreAcceptOK_payload_of e).cid ∈ conflictIds (g.machines dst).fields.Replica_st pl :=
    fun e he hs hsnd l1 f1 hl1 hf1 hcf =>
      known_conflict g h_records h_values h_voters dst hst e he hs hsnd l1 hl1 f1 hf1 pl hcf
  clear_premises
  pverify_auto

ordering_step ePreAccept =>
  have hv := preaccepts.preaccept_value h_preaccepts ⟨i, src, dst, E.ePreAccept pl⟩ ⟨pl, rfl⟩
  have hvd := preaccepts.preaccept_deps h_preaccepts ⟨i, src, dst, E.ePreAccept pl⟩ ⟨pl, rfl⟩
  have k1 : ∀ (e : Msg E), is_ePreAcceptOK e → sent e g →
      (ePreAcceptOK_payload_of e).sender = dst → ∀ (l1 l2 : MachineRef) (f1 f2 : tPa),
      is_Replica l1 g → is_Replica l2 g →
      (g.machines l1).fields.Replica_pa.get (ePreAcceptOK_payload_of e).cid = some f1 →
      (g.machines l2).fields.Replica_pa.get pl.cid = some f2 →
      (conflicts f1.cmd f2.cmd = true ∨ conflicts f2.cmd f1.cmd = true) →
      (ePreAcceptOK_payload_of e).cid ∈
        unionOf pl.deps (conflictIds (g.machines dst).fields.Replica_st pl.cmd) := by
    intro e he hs hsnd l1 l2 f1 f2 hl1 hl2 hf1 hf2 hc
    have h2 : pl.cmd = f2.cmd := hv ⟨l2⟩ hl2 f2 hlog hf2
    exact (unionOf_mem _ _ _).mpr (Or.inr
      (known_conflict g h_records h_values h_voters dst hst e he hs hsnd l1 hl1 f1 hf1 pl.cmd (by rw [h2]; exact hc)))
  have k2 : ∀ (l : MachineRef) (f : tPa) (y : tId), is_Replica l g →
      (g.machines l).fields.Replica_pa.get pl.cid = some f → y ∈ f.deps →
      y ∈ unionOf pl.deps (conflictIds (g.machines dst).fields.Replica_st pl.cmd) := by
    intro l f y hl hf hy
    have h2 := hvd ⟨l⟩ hl f hlog hf
    exact (unionOf_mem _ _ _).mpr (Or.inl ((h2 y).trans hy))
  clear hv hvd
  clear_premises
  pverify_auto
  all_goals
    (apply order_after_preaccept g dst pl.sender pl.cid _ (by assumption) k1 <;> assumption)

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.ePreAcceptOK_correct_ordering
  Replica.Run.eAccept_correct_ordering Replica.Run.eAcceptOK_correct_ordering
  Replica.Run.eCommit_correct_ordering Replica.Run.eRecover_correct_ordering
  Replica.Run.eRecoverOK_correct_ordering Replica.Run.eValidate_correct_ordering
  Replica.Run.eValidateOK_correct_ordering Replica.Run.eWaiting_correct_ordering
  Replica.Run.eDecidePreAccept_correct_ordering Replica.Run.eDecideAccept_correct_ordering
  Replica.Run.eStartRecover_correct_ordering Replica.Run.eDecideRecover_correct_ordering
  Replica.Run.eDecideValidate_correct_ordering Replica.Run.eWaitCommitted_correct_ordering
  Replica.Run.eWaitClear_correct_ordering Replica.Run.eWaitWaiting_correct_ordering
  Replica.Run.eWaitLate_correct_ordering Replica.Run.entry_correct_ordering
  Env.Run.entry_correct_ordering Replica.Run.eSubmit_correct_ordering
  Replica.Run.ePreAccept_correct_ordering

end EPaxos
