/-
EPaxos*: the obligations of the lemma `vorder` (what line 86 tells of two commands a replica
pre-accepted or validated), each with the premises it needs.
-/
import Examples.EPaxos.Visibility

namespace EPaxos
open PLean Std.WP

/-- No reply names a command that is not submitted yet. -/
theorem fresh_preok (g : GW) (hc : config g) (hsd : senders g) (hini : inits g)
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

/-- Nor a `ValidateOK`. -/
theorem fresh_validateok (g : GW) (hen : entries g) (dst : MachineRef) (hdst : is_Replica dst g)
    (n : Int) (hfresh : ¬ ({ rep := dst, num := n } : tId) ∈ (g.machines dst).fields.Replica_pa)
    (e : Msg E) (he : is_eValidateOK e) (hs : sent e g) :
    (eValidateOK_payload_of e).cid ≠ { rep := dst, num := n } := by
  intro hcid
  have := entries.validateok_sub hen e he ⟨dst⟩ hdst hs (by rw [hcid])
  rw [hcid] at this
  exact hfresh this

/-- A replica that pre-accepts `m` depends on every command it validated before whose initial
payload conflicts with `m`'s. -/
theorem preaccept_key (g : GW) (H : Inv g) (hvv : vval g) (hpa : preaccepts g) (i : Nat) (src dst : MachineRef)
    (hdst : is_Replica dst g) (pl : tPreAccept)
    (hlog : g.log i = some { src := src, dst := dst, ev := E.ePreAccept pl }) :
    ∀ (v : Msg E), is_eValidateOK v → sent v g → (eValidateOK_payload_of v).sender = dst →
      ∀ (li lj : MachineRef) (fi fj : tPa), is_Replica li g → is_Replica lj g →
      (g.machines li).fields.Replica_pa.get (eValidateOK_payload_of v).cid = some fi →
      (g.machines lj).fields.Replica_pa.get pl.cid = some fj → conflicts fi.cmd fj.cmd = true →
      (eValidateOK_payload_of v).cid ∈
        unionOf pl.deps (conflictIds (g.machines dst).fields.Replica_st pl.cmd) := by
  intro v hv hs hsnd li lj fi fj hli hlj hfi hfj hconf
  have hc0 := (records.preaccept_cmd H.hrec ⟨i, src, dst, E.ePreAccept pl⟩ ⟨pl, rfl⟩ hlog).1
  have hpv : pl.cmd = fj.cmd :=
    preaccepts.preaccept_value hpa ⟨i, src, dst, E.ePreAccept pl⟩ ⟨pl, rfl⟩ ⟨lj⟩ hlj fj hlog hfj
  exact (unionOf_mem _ _ _).mpr (Or.inr
    (vkey_validated g H hvv dst hdst pl.cmd hc0 v hv hs hsnd li fi hli hfi (by rw [hpv]; exact hconf)))

/-! ## A step that sends a `PreAcceptOK`

The solvers do not carry `vorder`'s decisions over such a step. The obligation proves instead
what the step changes (`hframe`): no machine's kind, no proposal, no record of a `PreAccept` but
a new one, and no message but a new `PreAcceptOK`; these lemmas carry `vorder` over. -/

theorem vp_transfer (g g' : GW) (hVP : validated_preok g)
    (hst : ∀ r, (g'.machines r).state = (g.machines r).state)
    (hac : ∀ r k, (g'.machines r).fields.Replica_ac.get k = (g.machines r).fields.Replica_ac.get k)
    (NewPa : MachineRef → tId → tPa → Prop)
    (hpa : ∀ r x f, (g'.machines r).fields.Replica_pa.get x = some f →
      (g.machines r).fields.Replica_pa.get x = some f ∨ NewPa r x f)
    (NewP : tPreAcceptOK → Prop)
    (hkeep : ∀ id p, g.log id = some p → g'.log id = some p)
    (hvok : ∀ id src tgt b, g'.log id = some { src := src, dst := tgt, ev := E.eValidateOK b } →
      g.log id = some { src := src, dst := tgt, ev := E.eValidateOK b })
    (hpok : ∀ id src tgt b, g'.log id = some { src := src, dst := tgt, ev := E.ePreAcceptOK b } →
      g.log id = some { src := src, dst := tgt, ev := E.ePreAcceptOK b } ∨ NewP b)
    (hfv : ∀ v, is_eValidateOK v → sent v g → ∀ r f, ¬ NewPa r (eValidateOK_payload_of v).cid f)
    (hfp : ∀ p, is_ePreAcceptOK p → sent p g → ∀ r f, ¬ NewPa r (ePreAcceptOK_payload_of p).cid f)
    (hnew : ∀ b, NewP b → ∀ v, is_eValidateOK v → sent v g →
      (eValidateOK_payload_of v).sender = b.sender →
      ∀ (li lj : MachineRef) (fi fj : tPa), is_Replica li g → is_Replica lj g →
      (g'.machines li).fields.Replica_pa.get (eValidateOK_payload_of v).cid = some fi →
      (g'.machines lj).fields.Replica_pa.get b.cid = some fj →
      (eValidateOK_payload_of v).cid ≠ b.cid → conflicts fi.cmd fj.cmd = true →
      (eValidateOK_payload_of v).cid ∈ b.deps) :
    validated_preok g' := by
  intro v hv p hp li hli lj hlj fi fj hsv hsp hsnd hne hfi hfj hconf hni hnj hinv
  have hli' : is_Replica li.ref g := by
    show (g.machines li.ref).state = _; rw [← hst]; exact hli
  have hlj' : is_Replica lj.ref g := by
    show (g.machines lj.ref).state = _; rw [← hst]; exact hlj
  obtain ⟨bv, hbv⟩ := hv
  have hsv' : sent v g := sent_of_log hbv (hvok _ _ _ _ (log_of_sent hbv hsv))
  obtain ⟨bp, hbp⟩ := hp
  rcases hpok _ _ _ _ (log_of_sent hbp hsp) with hold | hnp
  · have hsp' : sent p g := sent_of_log hbp hold
    have hfi' : (g.machines li.ref).fields.Replica_pa.get (eValidateOK_payload_of v).cid = some fi :=
      (hpa _ _ _ hfi).resolve_right (hfv v ⟨bv, hbv⟩ hsv' _ _)
    have hfj' : (g.machines lj.ref).fields.Replica_pa.get (ePreAcceptOK_payload_of p).cid = some fj :=
      (hpa _ _ _ hfj).resolve_right (hfp p ⟨bp, hbp⟩ hsp' _ _)
    exact jdec_frame hst hac hkeep
      (hVP v ⟨bv, hbv⟩ p ⟨bp, hbp⟩ li hli' lj hlj' fi fj hsv' hsp' hsnd hne hfi' hfj' hconf hni hnj hinv)
  · exfalso
    have hpb : ePreAcceptOK_payload_of p = bp := by simp only [ePreAcceptOK_payload_of, hbp]
    rw [hpb] at hsnd hne hfj hni
    exact hni (hnew bp hnp v ⟨bv, hbv⟩ hsv' hsnd li.ref lj.ref fi fj hli' hlj' hfi hfj hne hconf)

theorem vv_transfer (g g' : GW) (hVV : validated_pair g)
    (hst : ∀ r, (g'.machines r).state = (g.machines r).state)
    (hac : ∀ r k, (g'.machines r).fields.Replica_ac.get k = (g.machines r).fields.Replica_ac.get k)
    (NewPa : MachineRef → tId → tPa → Prop)
    (hpa : ∀ r x f, (g'.machines r).fields.Replica_pa.get x = some f →
      (g.machines r).fields.Replica_pa.get x = some f ∨ NewPa r x f)
    (hkeep : ∀ id p, g.log id = some p → g'.log id = some p)
    (hvok : ∀ id src tgt b, g'.log id = some { src := src, dst := tgt, ev := E.eValidateOK b } →
      g.log id = some { src := src, dst := tgt, ev := E.eValidateOK b })
    (hfv : ∀ v, is_eValidateOK v → sent v g → ∀ r f, ¬ NewPa r (eValidateOK_payload_of v).cid f) :
    validated_pair g' := by
  intro v hv w hw li hli lj hlj fi fj hsv hsw hsnd hne hfi hfj hconf h1 h2 h3 h4
  have hli' : is_Replica li.ref g := by
    show (g.machines li.ref).state = _; rw [← hst]; exact hli
  have hlj' : is_Replica lj.ref g := by
    show (g.machines lj.ref).state = _; rw [← hst]; exact hlj
  obtain ⟨bv, hbv⟩ := hv
  obtain ⟨bw, hbw⟩ := hw
  have hsv' : sent v g := sent_of_log hbv (hvok _ _ _ _ (log_of_sent hbv hsv))
  have hsw' : sent w g := sent_of_log hbw (hvok _ _ _ _ (log_of_sent hbw hsw))
  have hfi' := (hpa _ _ _ hfi).resolve_right (hfv v ⟨bv, hbv⟩ hsv' _ _)
  have hfj' := (hpa _ _ _ hfj).resolve_right (hfv w ⟨bw, hbw⟩ hsw' _ _)
  obtain ⟨e, he, hse, hor⟩ :=
    hVV v ⟨bv, hbv⟩ w ⟨bw, hbw⟩ li hli' lj hlj' fi fj hsv' hsw' hsnd hne hfi' hfj' hconf h1 h2 h3 h4
  refine ⟨e, he, hkeep _ _ hse, ?_⟩
  rcases hor with ⟨hc, hd⟩ | ⟨hc, hd⟩
  · exact Or.inl ⟨hc, doneHas_frame (j := (eValidateOK_payload_of w).cid) hst hac hd⟩
  · exact Or.inr ⟨hc, doneHas_frame (j := (eValidateOK_payload_of v).cid) hst hac hd⟩
/-! ## The other steps

Nor do the solvers carry `vorder` over the other steps. Their obligations prove instead what
the step changes (`vord_frame`): no machine's kind; of a proposal, not its command or its
dependencies, and no proposal is new; of a decision, not its command or its dependencies, and
it is not undone; a new decision is of a key no `AcceptOK` names; no message is dropped, no
`PreAcceptOK` is new, and a new `ValidateOK` is one line 86 tells of (`NewV`). -/

/-- A decision named by an `AcceptOK` carries over a step that keeps the command and the
dependencies of a decision, does not undo it, and makes new decisions only at keys no
`AcceptOK` names. -/
theorem jdec_carry {g g' : GW} (hst : ∀ r, (g'.machines r).state = (g.machines r).state)
    (hac1 : ∀ r k d', (g'.machines r).fields.Replica_ac.get k = some d' → ∀ d,
      (g.machines r).fields.Replica_ac.get k = some d →
      (d.done = true → d'.done = true) ∧ d'.cmd = d.cmd ∧ d'.deps = d.deps)
    (hac2 : ∀ r k d', (g'.machines r).fields.Replica_ac.get k = some d' →
      (g.machines r).fields.Replica_ac.get k = none →
      ∀ e, is_eAcceptOK e → sent e g →
        ¬ ((eAcceptOK_payload_of e).cid = k.cid ∧ (eAcceptOK_payload_of e).ballot = k.bal))
    (hkeep : ∀ id p, g.log id = some p → g'.log id = some p) {j i : tId} (h : JDec g j i) :
    JDec g' j i := by
  obtain ⟨e, he, hs, hcid, hd⟩ := h
  refine ⟨e, he, hkeep _ _ hs, hcid, ?_⟩
  intro ld hld d' hd'
  have hld' : is_Replica ld.ref g := by
    show (g.machines ld.ref).state = _; rw [← hst]; exact hld
  have hd'' : (g'.machines ld.ref).fields.Replica_ac.get
      ({ cid := j, bal := (eAcceptOK_payload_of e).ballot } : tKey) = some d' := hd'
  cases hgd : (g.machines ld.ref).fields.Replica_ac.get
      ({ cid := j, bal := (eAcceptOK_payload_of e).ballot } : tKey) with
  | none => exact absurd ⟨hcid, rfl⟩ (hac2 _ _ _ hd'' hgd e he hs)
  | some d =>
    obtain ⟨h1, h2, h3⟩ := hac1 _ _ _ hd'' d hgd
    obtain ⟨hdn, hc⟩ := hd ld hld' d hgd
    refine ⟨h1 hdn, ?_⟩
    rw [h2, h3]; exact hc

/-- `validated_pair`'s conclusion, from a decision of either command. -/
theorem vv_of_jdec {g : GW} {a b : tId} (h : JDec g a b ∨ JDec g b a) :
    ∃ e, is_eAcceptOK e ∧ sent e g ∧
      (((eAcceptOK_payload_of e).cid = a ∧ DoneHas g a (eAcceptOK_payload_of e).ballot b) ∨
       ((eAcceptOK_payload_of e).cid = b ∧ DoneHas g b (eAcceptOK_payload_of e).ballot a)) := by
  rcases h with ⟨e, he, hs, hc, hd⟩ | ⟨e, he, hs, hc, hd⟩
  · exact ⟨e, he, hs, Or.inl ⟨hc, hd⟩⟩
  · exact ⟨e, he, hs, Or.inr ⟨hc, hd⟩⟩

theorem jdec_of_vv {g : GW} {a b : tId}
    (h : ∃ e, is_eAcceptOK e ∧ sent e g ∧
      (((eAcceptOK_payload_of e).cid = a ∧ DoneHas g a (eAcceptOK_payload_of e).ballot b) ∨
       ((eAcceptOK_payload_of e).cid = b ∧ DoneHas g b (eAcceptOK_payload_of e).ballot a))) :
    JDec g a b ∨ JDec g b a := by
  obtain ⟨e, he, hs, ⟨hc, hd⟩ | ⟨hc, hd⟩⟩ := h
  · exact Or.inl ⟨e, he, hs, hc, hd⟩
  · exact Or.inr ⟨e, he, hs, hc, hd⟩

/-- What a step changes, as far as `vorder` is concerned; `NewV` holds of the payload of a new
`ValidateOK`. -/
def VFrame (g g' : GW) (NewV : tValidateOK → Prop) : Prop :=
  (∀ r, (g'.machines r).state = (g.machines r).state) ∧
  (∀ r k d', (g'.machines r).fields.Replica_ac.get k = some d' → ∀ d,
    (g.machines r).fields.Replica_ac.get k = some d →
    (d.done = true → d'.done = true) ∧ d'.cmd = d.cmd ∧ d'.deps = d.deps) ∧
  (∀ r k d', (g'.machines r).fields.Replica_ac.get k = some d' →
    (g.machines r).fields.Replica_ac.get k = none →
    ∀ e, is_eAcceptOK e → sent e g →
      ¬ ((eAcceptOK_payload_of e).cid = k.cid ∧ (eAcceptOK_payload_of e).ballot = k.bal)) ∧
  (∀ r x f', (g'.machines r).fields.Replica_pa.get x = some f' → ∀ f,
    (g.machines r).fields.Replica_pa.get x = some f → f'.cmd = f.cmd ∧ f'.deps = f.deps) ∧
  (∀ r x f', (g'.machines r).fields.Replica_pa.get x = some f' →
    (g.machines r).fields.Replica_pa.get x = none → False) ∧
  (∀ id p, g.log id = some p → g'.log id = some p) ∧
  (∀ id src tgt b, g'.log id = some { src := src, dst := tgt, ev := E.eValidateOK b } →
    g.log id = some { src := src, dst := tgt, ev := E.eValidateOK b } ∨ NewV b) ∧
  (∀ id src tgt b, g'.log id = some { src := src, dst := tgt, ev := E.ePreAcceptOK b } →
    g.log id = some { src := src, dst := tgt, ev := E.ePreAcceptOK b })

/-- `vorder` carries over a step that changes only what `VFrame` allows, given what line 86
tells of a new `ValidateOK` (`hnvp`, `hnvv`): there is at most one (`hnv1`). -/
theorem vord_transfer (g g' : GW) (hVP : validated_preok g) (hVV : validated_pair g)
    (NewV : tValidateOK → Prop) (hfr : VFrame g g' NewV)
    (hnv1 : ∀ b c, NewV b → NewV c → b.cid = c.cid)
    (hnvp : ∀ b, NewV b → ∀ (p : Msg E), is_ePreAcceptOK p → sent p g →
      (ePreAcceptOK_payload_of p).sender = b.sender →
      ∀ (li lj : MachineRef) (fi fj : tPa), is_Replica li g → is_Replica lj g →
      (g.machines li).fields.Replica_pa.get b.cid = some fi →
      (g.machines lj).fields.Replica_pa.get (ePreAcceptOK_payload_of p).cid = some fj →
      (ePreAcceptOK_payload_of p).cid ≠ b.cid → conflicts fi.cmd fj.cmd = true →
      ¬ b.cid ∈ (ePreAcceptOK_payload_of p).deps → ¬ (ePreAcceptOK_payload_of p).cid ∈ fi.deps →
      invHas b.inv (ePreAcceptOK_payload_of p).cid = false →
      JDec g (ePreAcceptOK_payload_of p).cid b.cid)
    (hnvv : ∀ b, NewV b → ∀ (w : Msg E), is_eValidateOK w → sent w g →
      (eValidateOK_payload_of w).sender = b.sender →
      ∀ (li lj : MachineRef) (fi fj : tPa), is_Replica li g → is_Replica lj g →
      (g.machines li).fields.Replica_pa.get b.cid = some fi →
      (g.machines lj).fields.Replica_pa.get (eValidateOK_payload_of w).cid = some fj →
      (eValidateOK_payload_of w).cid ≠ b.cid →
      (conflicts fi.cmd fj.cmd = true ∨ conflicts fj.cmd fi.cmd = true) →
      ¬ (eValidateOK_payload_of w).cid ∈ fi.deps → ¬ b.cid ∈ fj.deps →
      invHas b.inv (eValidateOK_payload_of w).cid = false →
      JDec g (eValidateOK_payload_of w).cid b.cid) :
    validated_preok g' ∧ validated_pair g' := by
  obtain ⟨hst, hac1, hac2, hpa1, hpa2, hkeep, hvok, hpok⟩ := hfr
  have rep : ∀ (l : Replica), is_Replica l.ref g' → is_Replica l.ref g := fun l h => by
    show (g.machines l.ref).state = _; rw [← hst]; exact h
  have pa_old : ∀ r x f', (g'.machines r).fields.Replica_pa.get x = some f' →
      ∃ f, (g.machines r).fields.Replica_pa.get x = some f ∧ f'.cmd = f.cmd ∧ f'.deps = f.deps := by
    intro r x f' h
    cases hg : (g.machines r).fields.Replica_pa.get x with
    | none => exact (hpa2 r x f' h hg).elim
    | some f => exact ⟨f, rfl, hpa1 r x f' h f hg⟩
  have jc : ∀ {j i : tId}, JDec g j i → JDec g' j i := fun h => jdec_carry hst hac1 hac2 hkeep h
  have vok : ∀ (v : Msg E) (bv : tValidateOK), v.ev = E.eValidateOK bv → sent v g' →
      sent v g ∨ NewV (eValidateOK_payload_of v) := by
    intro v bv hbv hs
    have hvb : eValidateOK_payload_of v = bv := by simp only [eValidateOK_payload_of, hbv]
    rcases hvok _ _ _ _ (log_of_sent hbv hs) with h | h
    · exact Or.inl (sent_of_log hbv h)
    · rw [hvb]; exact Or.inr h
  constructor
  · intro v hv p hp li hli lj hlj fi fj hsv hsp hsnd hne hfi hfj hconf hni hnj hinv
    have hli' := rep li hli
    have hlj' := rep lj hlj
    obtain ⟨bp, hbp⟩ := hp
    have hsp' : sent p g := sent_of_log hbp (hpok _ _ _ _ (log_of_sent hbp hsp))
    obtain ⟨fi0, hfi0, hc1, hd1⟩ := pa_old _ _ _ hfi
    obtain ⟨fj0, hfj0, hc2, -⟩ := pa_old _ _ _ hfj
    rw [hc1, hc2] at hconf
    rw [hd1] at hnj
    obtain ⟨bv, hbv⟩ := hv
    rcases vok v bv hbv hsv with hsv' | hnv
    · exact jc (hVP v ⟨bv, hbv⟩ p ⟨bp, hbp⟩ li hli' lj hlj' fi0 fj0 hsv' hsp' hsnd hne hfi0 hfj0
        hconf hni hnj hinv)
    · exact jc (hnvp _ hnv p ⟨bp, hbp⟩ hsp' hsnd.symm li.ref lj.ref fi0 fj0 hli' hlj' hfi0 hfj0
        (Ne.symm hne) hconf hni hnj hinv)
  · intro v hv w hw li hli lj hlj fi fj hsv hsw hsnd hne hfi hfj hconf h1 h2 h3 h4
    have hli' := rep li hli
    have hlj' := rep lj hlj
    obtain ⟨fi0, hfi0, hc1, hd1⟩ := pa_old _ _ _ hfi
    obtain ⟨fj0, hfj0, hc2, hd2⟩ := pa_old _ _ _ hfj
    rw [hc1, hc2] at hconf
    rw [hd1] at h1
    rw [hd2] at h2
    obtain ⟨bv, hbv⟩ := hv
    obtain ⟨bw, hbw⟩ := hw
    refine vv_of_jdec ?_
    rcases vok v bv hbv hsv with hsv' | hnv <;> rcases vok w bw hbw hsw with hsw' | hnw
    · rcases jdec_of_vv (hVV v ⟨bv, hbv⟩ w ⟨bw, hbw⟩ li hli' lj hlj' fi0 fj0 hsv' hsw' hsnd hne
          hfi0 hfj0 hconf h1 h2 h3 h4) with h | h
      · exact Or.inl (jc h)
      · exact Or.inr (jc h)
    · exact Or.inr (jc (hnvv _ hnw v ⟨bv, hbv⟩ hsv' hsnd lj.ref li.ref fj0 fi0 hlj' hli' hfj0 hfi0
        hne (Or.inr hconf) h2 h1 h4))
    · exact Or.inl (jc (hnvv _ hnv w ⟨bw, hbw⟩ hsw' hsnd.symm li.ref lj.ref fi0 fj0 hli' hlj' hfi0
        hfj0 (Ne.symm hne) (Or.inl hconf) h1 h2 h3))
    · exact absurd (hnv1 _ _ hnv hnw) hne

open Lean in
set_option hygiene false in
/-- The obligation of a step that sends no `ValidateOK`: the solvers prove what it changes
(`VFrame`), from what `pre` states before the premises go, and `vord_transfer` the rest. -/
local macro "vord_frame " ev:ident " => " pre:tacticSeq : command => do
  let h := mkIdent (`Replica.Run ++ ev.getId.eraseMacroScopes.appendAfter "_handler")
  `(vorder_step $ev =>
      ($pre)
      clear_premises
      obtain ⟨hVP, hVV⟩ := hT
      intro hpe hwa hha
      have hframe : RunPost (fun g' => VFrame g g' (fun _ => False))
          (GWorld.consume g i) dst (g.machines dst) ($h pl) := by
        clear hVP hVV; unfold VFrame; pverify_auto
      exact RunPost.mono (fun g' h => vord_transfer g g' hVP hVV _ h (fun _ _ h _ => False.elim h)
        (fun _ h => False.elim h) (fun _ h => False.elim h)) hframe)

open Lean in
set_option hygiene false in
/-- The same for a machine's entry. -/
local macro "vord_entry_frame " mach:ident : command => do
  let h := mkIdent (mach.getId.eraseMacroScopes ++ `Run ++ `entry)
  `(vorder_entry $mach =>
      clear_premises
      obtain ⟨hVP, hVV⟩ := hT
      intro hs hp hh
      have hframe : RunPost (fun g' => VFrame g g' (fun _ => False))
          g m { g.machines m with pending := none } ($h arg) := by
        clear hVP hVV; unfold VFrame; pverify_auto
      exact RunPost.mono (fun g' h => vord_transfer g g' hVP hVV _ h (fun _ _ h _ => False.elim h)
        (fun _ h => False.elim h) (fun _ h => False.elim h)) hframe)

set_option hygiene false in
/-- A decision `dst` makes is of a key no `AcceptOK` names, and that has no decision yet. -/
local macro "vfacts" : tactic => `(tactic| (
  have hna := noacc_unended g h_config h_owners h_stages h_vacc dst hst
  have hns := noacc_slow g h_config h_leaders h_owners h_stages h_vacc dst hst
  have hae : ∀ (k : tKey) (a : tRc), (g.machines dst).fields.Replica_rc.get k = some a →
      k ∈ (g.machines dst).fields.Replica_ac → a.stage = 3 :=
    stages.ac_ended h_stages ⟨dst⟩ hst
  have hss : ∀ (x : tId) (a : tPa), (g.machines dst).fields.Replica_pa.get x = some a →
      ({ cid := x, bal := 0 } : tKey) ∈ (g.machines dst).fields.Replica_ac →
      a.done = true ∧ a.fast = false :=
    stages.slow_started h_stages ⟨dst⟩ hst))


vorder_step eSubmit =>
  have hfresh : ¬ ({ rep := dst, num := (g.machines dst).fields.Replica_next } : tId) ∈
        (g.machines dst).fields.Replica_pa →
      (∀ (e : Msg E), is_ePreAcceptOK e → sent e g → (ePreAcceptOK_payload_of e).cid ≠
        { rep := dst, num := (g.machines dst).fields.Replica_next }) ∧
      (∀ (e : Msg E), is_eValidateOK e → sent e g → (eValidateOK_payload_of e).cid ≠
        { rep := dst, num := (g.machines dst).fields.Replica_next }) ∧
      (∀ (l : MachineRef), is_Replica l g →
        ¬ ({ rep := dst, num := (g.machines dst).fields.Replica_next } : tId) ∈
          (g.machines l).fields.Replica_pa) := by
    intro hfresh
    refine ⟨fun e he hs => fresh_preok g h_config h_senders h_inits h_voters dst hst _ hfresh e he hs,
      fun e he hs => fresh_validateok g h_entries dst hst _ hfresh e he hs, ?_⟩
    intro l hl hm
    have hld : l = dst := owners.pa_owner h_owners ⟨l⟩ hl _ hm
    rw [hld] at hm
    exact hfresh hm
  have kv := fun (h0 : pl ≠ 0) => vkey_validated g theInv h_vval dst hst pl h0
  clear_premises
  obtain ⟨hVP, hVV⟩ := hT
  intro hpe hwa hha
  have hframe : RunPost (fun g' =>
      (∀ r, (g'.machines r).state = (g.machines r).state) ∧
      (∀ r k, (g'.machines r).fields.Replica_ac.get k = (g.machines r).fields.Replica_ac.get k) ∧
      (∀ r x f, (g'.machines r).fields.Replica_pa.get x = some f →
        (g.machines r).fields.Replica_pa.get x = some f ∨
        (r = dst ∧ x = { rep := dst, num := (g.machines dst).fields.Replica_next } ∧
          ¬ ({ rep := dst, num := (g.machines dst).fields.Replica_next } : tId) ∈
            (g.machines dst).fields.Replica_pa ∧ f.cmd = pl)) ∧
      (∀ id p, g.log id = some p → g'.log id = some p) ∧
      (∀ id src tgt b, g'.log id = some { src := src, dst := tgt, ev := E.eValidateOK b } →
        g.log id = some { src := src, dst := tgt, ev := E.eValidateOK b }) ∧
      (∀ id src tgt b, g'.log id = some { src := src, dst := tgt, ev := E.ePreAcceptOK b } →
        g.log id = some { src := src, dst := tgt, ev := E.ePreAcceptOK b } ∨
        (b.sender = dst ∧ b.cid = { rep := dst, num := (g.machines dst).fields.Replica_next } ∧
          b.deps = conflictIds (g.machines dst).fields.Replica_st pl ∧ pl ≠ 0 ∧
          ¬ ({ rep := dst, num := (g.machines dst).fields.Replica_next } : tId) ∈
            (g.machines dst).fields.Replica_pa)))
      (GWorld.consume g i) dst (g.machines dst) (Replica.Run.eSubmit_handler pl) := by
    clear kv hVP hVV hfresh
    pverify_auto
  refine RunPost.mono (fun g' h => ?_) hframe
  obtain ⟨h1, h2, h3, h4, h5, h6⟩ := h
  refine ⟨vp_transfer g g' hVP h1 h2 _ h3 _ h4 h5 h6 ?_ ?_ ?_, vv_transfer g g' hVV h1 h2 _ h3 h4 h5 ?_⟩
  · rintro v hv hsv r f ⟨-, hx, hfr, -⟩
    exact (hfresh hfr).2.1 v hv hsv hx
  · rintro p hp hsp r f ⟨-, hx, hfr, -⟩
    exact (hfresh hfr).1 p hp hsp hx
  · rintro b ⟨hbs, hbc, hbd, h0, hfr⟩ v hv hsv hsnd li lj fi fj hli hlj hfi hfj hne hconf
    rw [hbd]
    rw [hbs] at hsnd
    have hvc : (eValidateOK_payload_of v).cid ≠
        { rep := dst, num := (g.machines dst).fields.Replica_next } :=
      (hfresh hfr).2.1 v hv hsv
    have hfi' := (h3 _ _ _ hfi).resolve_right (fun h => hvc h.2.1)
    rw [hbc] at hfj
    rcases h3 _ _ _ hfj with hfj' | ⟨-, -, -, hcm⟩
    · exact absurd (mem_of_get hfj') ((hfresh hfr).2.2 lj hlj)
    · exact kv h0 v hv hsv hsnd li fi hli hfi' (by rw [← hcm]; exact hconf)
  · rintro v hv hsv r f ⟨-, hx, hfr, -⟩
    exact (hfresh hfr).2.1 v hv hsv hx

vorder_step ePreAccept =>
  have kv := preaccept_key g theInv h_vval h_preaccepts i src dst hst pl hlog
  clear_premises
  obtain ⟨hVP, hVV⟩ := hT
  intro hpe hwa hha
  have hframe : RunPost (fun g' =>
      (∀ r, (g'.machines r).state = (g.machines r).state) ∧
      (∀ r k, (g'.machines r).fields.Replica_ac.get k = (g.machines r).fields.Replica_ac.get k) ∧
      (∀ r x f, (g'.machines r).fields.Replica_pa.get x = some f →
        (g.machines r).fields.Replica_pa.get x = some f ∨ False) ∧
      (∀ id p, g.log id = some p → g'.log id = some p) ∧
      (∀ id src tgt b, g'.log id = some { src := src, dst := tgt, ev := E.eValidateOK b } →
        g.log id = some { src := src, dst := tgt, ev := E.eValidateOK b }) ∧
      (∀ id src tgt b, g'.log id = some { src := src, dst := tgt, ev := E.ePreAcceptOK b } →
        g.log id = some { src := src, dst := tgt, ev := E.ePreAcceptOK b } ∨
        (b.sender = dst ∧ b.cid = pl.cid ∧
          b.deps = unionOf pl.deps (conflictIds (g.machines dst).fields.Replica_st pl.cmd))))
      (GWorld.consume g i) dst (g.machines dst) (Replica.Run.ePreAccept_handler pl) := by
    clear kv hVP hVV
    pverify_auto
  refine RunPost.mono (fun g' h => ?_) hframe
  obtain ⟨h1, h2, h3, h4, h5, h6⟩ := h
  refine ⟨vp_transfer g g' hVP h1 h2 (fun _ _ _ => False) h3 _ h4 h5 h6 (fun _ _ _ _ _ h => h)
    (fun _ _ _ _ _ h => h) ?_, vv_transfer g g' hVV h1 h2 (fun _ _ _ => False) h3 h4 h5
    (fun _ _ _ _ _ h => h)⟩
  rintro b ⟨hbs, hbc, hbd⟩ v hv hsv hsnd li lj fi fj hli hlj hfi hfj hne hconf
  rw [hbd]
  rw [hbs] at hsnd
  rw [hbc] at hfj
  exact kv v hv hsv hsnd li lj fi fj hli hlj ((h3 _ _ _ hfi).resolve_right id)
    ((h3 _ _ _ hfj).resolve_right id) hconf

vord_frame ePreAcceptOK => skip
vord_frame eAccept => skip
vord_frame eAcceptOK => skip
vord_frame eCommit => skip
vord_frame eRecover => skip
vord_frame eRecoverOK => skip

vorder_step eValidate =>
  have hcD : ∀ (li : MachineRef) (fi : tPa), is_Replica li g →
      (g.machines li).fields.Replica_pa.get pl.cid = some fi → pl.cmd = fi.cmd ∧ pl.deps.Equiv fi.deps :=
    fun li fi hli hfi =>
      ⟨validations.validate_value h_validations ⟨i, src, dst, E.eValidate pl⟩ ⟨pl, rfl⟩ ⟨li⟩ hli fi
        hlog hfi,
       validations.validate_deps h_validations ⟨i, src, dst, E.eValidate pl⟩ ⟨pl, rfl⟩ ⟨li⟩ hli fi
        hlog hfi⟩
  have k1 := vkey_preok g theInv dst hst pl.cid pl.cmd pl.deps hcD
  have k2 := vkey_pair g theInv h_vval dst hst pl.cid pl.cmd pl.deps hcD
  clear hcD
  clear_premises
  obtain ⟨hVP, hVV⟩ := hT
  intro hpe hwa hha
  have hframe : RunPost (fun g' => VFrame g g' (fun b => b.sender = dst ∧ b.cid = pl.cid ∧
        b.inv = invalidators (g.machines dst).fields.Replica_st pl.cid pl.cmd pl.deps))
      (GWorld.consume g i) dst (g.machines dst) (Replica.Run.eValidate_handler pl) := by
    clear k1 k2 hVP hVV; unfold VFrame; pverify_auto
  refine RunPost.mono (fun g' h => ?_) hframe
  refine vord_transfer g g' hVP hVV _ h ?_ ?_ ?_
  · rintro b c ⟨-, hb, -⟩ ⟨-, hc, -⟩
    exact hb.trans hc.symm
  · rintro b ⟨hs, hc, hi⟩ p hp hsp hsnd li lj fi fj hli hlj hfi hfj hne hconf hni hnj hinv
    rw [hc] at hfi hne hni ⊢
    rw [hi] at hinv
    rw [hs] at hsnd
    exact k1 p hp hsp hsnd li lj fi fj hli hlj hfi hfj hne hconf hni hnj hinv
  · rintro b ⟨hs, hc, hi⟩ w hw hsw hsnd li lj fi fj hli hlj hfi hfj hne hconf hnj hni hinv
    rw [hc] at hfi hne hni ⊢
    rw [hi] at hinv
    rw [hs] at hsnd
    exact k2 w hw hsw hsnd li lj fi fj hli hlj hfi hfj hne hconf hnj hni hinv

vord_frame eValidateOK => skip
vord_frame eWaiting => skip
vord_frame eDecidePreAccept => vfacts
vord_frame eDecideAccept => skip
vord_frame eStartRecover => skip

vorder_step eDecideRecover =>
  have hcD : ∀ (k : tKey) (a : tRc), (g.machines dst).fields.Replica_rc.get k = some a →
      a.pany = true → ∀ (li : MachineRef) (fi : tPa), is_Replica li g →
      (g.machines li).fields.Replica_pa.get k.cid = some fi →
      a.pcmd = fi.cmd ∧ a.pdeps.Equiv fi.deps :=
    fun k a ha hp li fi hli hfi =>
      ⟨candidates.rc_cand h_candidates ⟨dst⟩ hst ⟨li⟩ hli k a fi ha hp hfi,
       candidates.rc_cand_deps h_candidates ⟨dst⟩ hst ⟨li⟩ hli k a fi ha hp hfi⟩
  have k1 := fun (k : tKey) (a : tRc) (ha : (g.machines dst).fields.Replica_rc.get k = some a)
      (hp : a.pany = true) => vkey_preok g theInv dst hst k.cid a.pcmd a.pdeps (hcD k a ha hp)
  have k2 := fun (k : tKey) (a : tRc) (ha : (g.machines dst).fields.Replica_rc.get k = some a)
      (hp : a.pany = true) => vkey_pair g theInv h_vval dst hst k.cid a.pcmd a.pdeps (hcD k a ha hp)
  clear hcD
  vfacts
  clear_premises
  obtain ⟨hVP, hVV⟩ := hT
  intro hpe hwa hha
  have hframe : RunPost (fun g' => VFrame g g' (fun b => b.sender = dst ∧ b.cid = pl ∧
        ({ cid := pl, bal := b.ballot } : tKey) ∈ (g.machines dst).fields.Replica_rc ∧
        ∀ (a : tRc), (g.machines dst).fields.Replica_rc.get { cid := pl, bal := b.ballot } = some a →
          a.pany = true ∧ b.inv = invalidators (g.machines dst).fields.Replica_st pl a.pcmd a.pdeps))
      (GWorld.consume g i) dst (g.machines dst) (Replica.Run.eDecideRecover_handler pl) := by
    clear k1 k2 hVP hVV; unfold VFrame; pverify_auto
  refine RunPost.mono (fun g' h => ?_) hframe
  refine vord_transfer g g' hVP hVV _ h ?_ ?_ ?_
  · rintro b c ⟨-, hb, -⟩ ⟨-, hc, -⟩
    exact hb.trans hc.symm
  · rintro b ⟨hs, hc, hm, hall⟩ p hp hsp hsnd li lj fi fj hli hlj hfi hfj hne hconf hni hnj hinv
    obtain ⟨a, ha⟩ := get_of_mem hm
    obtain ⟨hpy, hi⟩ := hall a ha
    rw [hc] at hfi hne hni ⊢
    rw [hi] at hinv
    rw [hs] at hsnd
    exact k1 _ a ha hpy p hp hsp hsnd li lj fi fj hli hlj hfi hfj hne hconf hni hnj hinv
  · rintro b ⟨hs, hc, hm, hall⟩ w hw hsw hsnd li lj fi fj hli hlj hfi hfj hne hconf hnj hni hinv
    obtain ⟨a, ha⟩ := get_of_mem hm
    obtain ⟨hpy, hi⟩ := hall a ha
    rw [hc] at hfi hne hni ⊢
    rw [hi] at hinv
    rw [hs] at hsnd
    exact k2 _ a ha hpy w hw hsw hsnd li lj fi fj hli hlj hfi hfj hne hconf hnj hni hinv

vord_frame eDecideValidate => vfacts
vord_frame eWaitCommitted => vfacts
vord_frame eWaitClear => vfacts
vord_frame eWaitWaiting => vfacts
vord_frame eWaitLate => vfacts
vord_entry_frame Replica
vord_entry_frame Env

/-! The theorems of this file are obligations of `#pverify EPaxos`: they are tagged here, together
(see `lemma_step` in `Examples/EPaxos/Basics.lean`). -/

attribute [pverifyProof] Replica.Run.eSubmit_correct_vorder Replica.Run.ePreAccept_correct_vorder
  Replica.Run.ePreAcceptOK_correct_vorder Replica.Run.eAccept_correct_vorder
  Replica.Run.eAcceptOK_correct_vorder Replica.Run.eCommit_correct_vorder
  Replica.Run.eRecover_correct_vorder Replica.Run.eRecoverOK_correct_vorder
  Replica.Run.eValidate_correct_vorder Replica.Run.eValidateOK_correct_vorder
  Replica.Run.eWaiting_correct_vorder Replica.Run.eDecidePreAccept_correct_vorder
  Replica.Run.eDecideAccept_correct_vorder Replica.Run.eStartRecover_correct_vorder
  Replica.Run.eDecideRecover_correct_vorder Replica.Run.eDecideValidate_correct_vorder
  Replica.Run.eWaitCommitted_correct_vorder Replica.Run.eWaitClear_correct_vorder
  Replica.Run.eWaitWaiting_correct_vorder Replica.Run.eWaitLate_correct_vorder
  Replica.Run.entry_correct_vorder Env.Run.entry_correct_vorder

end EPaxos
