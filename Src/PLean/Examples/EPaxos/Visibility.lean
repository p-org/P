/-
EPaxos*: the argument for Visibility (the paper's Invariant 2), as lemmas about one world. See
`Examples/EPaxos/Model.lean` for the outline.

A value of a command that is decided with a payload other than `Nop` has one of two roots
(Propositions 17 and 18 of the paper): a quorum answered the command's `PreAccept` with
dependencies within it (`Root1`: the fast path, or the slow path at ballot 0), or a recovery
validated it and proposed it at line 64 or 73 (`Root2`). For two such values of conflicting
commands, a replica of both quorums relates them: Invariant 8 when both are of the first kind,
and otherwise what line 86 told the recovery (`vorder`, `vdecided`, `out_64_none`).
-/
import Examples.EPaxos.Agreement

namespace EPaxos
open PLean Std.WP

/-! ## The invariants of the new lemmas -/

open Lean in
/-- `projections L : inv₁ … invₙ` declares `L.invᵢ`, the `i`-th conjunct of `L g`. -/
local macro "projections " lem:ident " : " invs:ident* : command => do
  let n := invs.size
  let mut cmds : Array (TSyntax `command) := #[]
  for j in [0:n] do
    let mut t : TSyntax `term ← `(h)
    for _ in [0:j] do
      t ← `(($t).2)
    if j + 1 < n then
      t ← `(($t).1)
    let name := mkIdent (lem.getId ++ invs[j]!.getId)
    cmds := cmds.push (← `(theorem $name {g : GW} (h : $lem g) : $(invs[j]!) g := $t))
  return ⟨mkNullNode cmds⟩

projections vacc : acceptok_leader acceptok_proposed
projections vval : validate_ballot validated_known validated_rec
projections vrc : rc_vacks rc_vquorum out_64_none
projections vwitness : vacks_replied
projections vdecided : out_73_decided
projections vorder : validated_preok validated_pair
projections visible : visibility

/-! ## What the model's functions compute -/

theorem noInv_none (a : PSet tInv) (h : noInv a = true) (y : tInv) : ¬ y ∈ a := by
  intro hy
  have hs : y ∈ a.support := (mem_support_iff a y).mpr hy
  unfold noInv at h
  rw [List.isEmpty_iff] at h
  rw [h] at hs
  cases hs

theorem allClear_spec (m : PMap tId tRec) (a : PSet tInv) (i : tId) (h : allClear m a i = true)
    (y : tInv) (hy : y ∈ a) :
    ∃ r, m.get y.cid = some r ∧ r.phase = tPhase.Committed ∧ (r.cmd = 1 ∨ i ∈ r.dep) := by
  unfold allClear at h
  have hs := List.all_eq_true.mp h y ((mem_support_iff a y).mpr hy)
  cases hg : m.get y.cid with
  | none => rw [hg] at hs; cases hs
  | some r =>
    rw [hg] at hs
    exact ⟨r, rfl, of_decide_eq_true hs⟩

theorem ite_mem_iff {T : Type} [DecidableEq T] {p : Prop} [Decidable p] {a b : PSet T} {y : T} :
    y ∈ (if p then a else b) ↔ (p ∧ y ∈ a) ∨ (¬ p ∧ y ∈ b) := by
  by_cases hp : p
  · rw [ite_eq_left_of_eq_true _ _ (eq_true hp)]; exact ⟨fun h => Or.inl ⟨hp, h⟩, fun h => h.elim (·.2) (absurd hp ·.1)⟩
  · rw [ite_eq_right_of_eq_false _ _ (eq_false hp)]; exact ⟨fun h => Or.inr ⟨hp, h⟩, fun h => h.elim (absurd ·.1 hp) (·.2)⟩

theorem invHas_false (a : PSet tInv) (x : tId) : invHas a x = false ↔ ∀ y, y ∈ a → y.cid ≠ x := by
  unfold invHas
  constructor
  · intro h y hy hc
    have : a.support.any (fun (y : tInv) => decide (y.cid = x)) = true :=
      List.any_eq_true.mpr ⟨y, (mem_support_iff a y).mpr hy, decide_eq_true hc⟩
    rw [h] at this; cases this
  · intro h
    cases hb : a.support.any (fun (y : tInv) => decide (y.cid = x)) with
    | false => rfl
    | true =>
      obtain ⟨y, hy, hc⟩ := List.any_eq_true.mp hb
      exact absurd (of_decide_eq_true hc) (h y ((mem_support_iff a y).mp hy))

/-- The entry line 86 makes of a command `x` the replica knows, when `x` qualifies. -/
theorem invalidators_mem (m : PMap tId tRec) (i : tId) (c : Int) (d : PSet tId) (x : tId)
    (r : tRec) (hr : m.get x = some r) (hent : invEntry i c d x r) :
    ({ cid := x, com := decide (r.phase = tPhase.Committed), bal := r.abal } : tInv) ∈
      invalidators m i c d := by
  unfold invalidators
  rw [mem_foldl_step _ (fun a y => ∃ r0, m.get a = some r0 ∧ invEntry i c d a r0 ∧
      y = ({ cid := a, com := decide (r0.phase = tPhase.Committed), bal := r0.abal } : tInv))]
  · refine Or.inr ⟨x, ?_, r, hr, hent, rfl⟩
    rw [mem_support_iff]
    show m.keySet.mem x = true
    rw [PMap.mem_keySet, hr]; rfl
  · intro acc a y
    cases hg : m.get a with
    | none => simp
    | some r0 =>
      dsimp only
      rw [ite_mem_iff]
      by_cases hc0 : invEntry i c d a r0
      · constructor
        · rintro (⟨-, h⟩ | ⟨hn, -⟩)
          · rcases (mem_add_iff _ _ _).mp h with rfl | h
            · exact Or.inr ⟨r0, rfl, hc0, rfl⟩
            · exact Or.inl h
          · exact absurd hc0 hn
        · rintro (h | ⟨r1, hr1, -, rfl⟩)
          · exact Or.inl ⟨hc0, (mem_add_iff _ _ _).mpr (Or.inr h)⟩
          · cases hr1; exact Or.inl ⟨hc0, (mem_add_iff _ _ _).mpr (Or.inl rfl)⟩
      · constructor
        · rintro (⟨hp, -⟩ | ⟨-, h⟩)
          · exact absurd hp hc0
          · exact Or.inl h
        · rintro (h | ⟨r1, hr1, h1, -⟩)
          · exact Or.inr ⟨hc0, h⟩
          · cases hr1; exact absurd h1 hc0

/-! ## The quorums -/

theorem qsize_pos (g : GW) (H : Inv g) : (1 : Int) ≤ qsize := by
  have hb := sizes.bounds H.hsz
  unfold qsize; omega

theorem exists_mem_of_card {T : Type} [DecidableEq T] (s : PSet T) (h : (1 : Int) ≤ (s.card : Int)) :
    ∃ y, y ∈ s := by
  have hpos : 0 < s.support.length := by
    show 0 < s.card
    omega
  obtain ⟨y, hy⟩ := List.exists_mem_of_length_pos hpos
  exact ⟨y, (mem_support_iff s y).mp hy⟩

/-- Two quorums of replicas share a replica. -/
theorem quorums_meet (g : GW) (H : Inv g) (s t : PSet MachineRef)
    (hs : ∀ y, y ∈ s → y ∈ replicas) (ht : ∀ y, y ∈ t → y ∈ replicas)
    (hqs : qsize ≤ (s.card : Int)) (hqt : qsize ≤ (t.card : Int)) : ∃ y, y ∈ s ∧ y ∈ t := by
  have hb := sizes.bounds H.hsz
  exact PSet.quorum_intersect hs ht (by unfold qsize at hqs hqt; omega)

/-! ## Where a decided value comes from (Propositions 17 and 18) -/

/-- `y` answered the `PreAccept` of `i` with dependencies within `D`. -/
def Voted (g : GW) (i : tId) (D : PSet tId) (y : MachineRef) : Prop :=
  ∃ e, is_ePreAcceptOK e ∧ sent e g ∧ (ePreAcceptOK_payload_of e).sender = y ∧
    (ePreAcceptOK_payload_of e).cid = i ∧ ∀ z, z ∈ (ePreAcceptOK_payload_of e).deps → z ∈ D

/-- A quorum answered the `PreAccept` of `i` with dependencies within `D`, and `c` is `i`'s
payload. -/
def Root1 (g : GW) (i : tId) (c : Int) (D : PSet tId) : Prop :=
  ∃ (l0 : MachineRef) (f : tPa) (Q : PSet MachineRef), is_Replica l0 g ∧
    (g.machines l0).fields.Replica_pa.get i = some f ∧ c = f.cmd ∧
    (∀ y, y ∈ Q → y ∈ replicas) ∧ qsize ≤ (Q.card : Int) ∧ ∀ y, y ∈ Q → Voted g i D y

/-- A recovery of `i` validated `(c, D)` and proposed it, at line 64 or 73. -/
def Root2 (g : GW) (i : tId) (c : Int) (D : PSet tId) : Prop :=
  ∃ (l2 : MachineRef) (k : tKey) (a : tRc), is_Replica l2 g ∧
    (g.machines l2).fields.Replica_rc.get k = some a ∧ k.cid = i ∧ a.stage = 3 ∧
    (a.out = 64 ∨ a.out = 73) ∧ Same c D a.pcmd a.pdeps

def Root (g : GW) (i : tId) (c : Int) (D : PSet tId) : Prop := Root1 g i c D ∨ Root2 g i c D

theorem Root1.of_same {g : GW} {i : tId} {c1 c2 : Int} {D1 D2 : PSet tId} (h : Root1 g i c1 D1)
    (hs : Same c1 D1 c2 D2) : Root1 g i c2 D2 := by
  obtain ⟨l0, f, Q, h1, h2, h3, h4, h5, h6⟩ := h
  refine ⟨l0, f, Q, h1, h2, hs.1.symm.trans h3, h4, h5, fun y hy => ?_⟩
  obtain ⟨e, he, hse, hsnd, hcid, hd⟩ := h6 y hy
  exact ⟨e, he, hse, hsnd, hcid, fun z hz => (hs.2 z).symm.trans (hd z hz)⟩

theorem Root.of_same {g : GW} {i : tId} {c1 c2 : Int} {D1 D2 : PSet tId} (h : Root g i c1 D1)
    (hs : Same c1 D1 c2 D2) : Root g i c2 D2 := by
  rcases h with h | ⟨l2, k, a, h1, h2, h3, h4, h5, h6⟩
  · exact Or.inl (h.of_same hs)
  · exact Or.inr ⟨l2, k, a, h1, h2, h3, h4, h5, hs.symm.trans h6⟩

/-- The fast path's value: its fast voters. -/
theorem root_fast (g : GW) (H : Inv g) (l0 : MachineRef) (hl0 : is_Replica l0 g) (i : tId)
    (f : tPa) (hf : (g.machines l0).fields.Replica_pa.get i = some f)
    (hF : fsize ≤ (f.eqs.card : Int)) : Root1 g i f.cmd f.deps := by
  refine ⟨l0, f, f.eqs, hl0, hf, rfl, ?_, ?_, ?_⟩
  · intro y hy
    exact senders.pa_acks H.hsd ⟨l0⟩ hl0 i f y hf (phase1.eqs_acks H.hph ⟨l0⟩ hl0 i f y hf hy)
  · have hb := sizes.bounds H.hsz
    unfold fsize at hF; unfold qsize; omega
  · intro y hy
    obtain ⟨e, he, hs, hsnd, hcid, hd⟩ := voter_reply g H l0 hl0 i f hf y hy
    exact ⟨e, he, hs, hsnd, hcid, fun z hz => (hd z).symm.trans hz⟩

/-- The slow path's value at ballot 0: the replies of the quorum. -/
theorem root_slow (g : GW) (H : Inv g) (l : MachineRef) (hl : is_Replica l g) (k : tKey)
    (d : tAc) (hd : (g.machines l).fields.Replica_ac.get k = some d) (hb0 : k.bal = 0) :
    Root1 g k.cid d.cmd d.deps := by
  obtain ⟨fx, hfx⟩ := get_of_mem (owners.ac_start H.ho ⟨l⟩ hl k (mem_of_get hd) hb0)
  have hk : k = { cid := k.cid, bal := 0 } := by rw [← hb0]
  have hd' : (g.machines l).fields.Replica_ac.get ({ cid := k.cid, bal := 0 } : tKey) = some d := by
    rw [← hk]; exact hd
  have hsv := phase1.slow_value H.hph ⟨l⟩ hl k.cid fx d hfx hd'
  have hsvd := phase1.slow_deps H.hph ⟨l⟩ hl k.cid fx d hfx hd'
  have hss := stages.slow_started H.hstg ⟨l⟩ hl k.cid fx hfx (mem_of_get hd')
  have hQ := phase1.pa_done H.hph ⟨l⟩ hl k.cid fx hfx hss.1
  refine ⟨l, fx, fx.acks, hl, hfx, hsv, ?_, hQ, ?_⟩
  · intro y hy
    exact senders.pa_acks H.hsd ⟨l⟩ hl k.cid fx y hfx hy
  · intro y hy
    obtain ⟨e, he, hs, hsnd, hcid⟩ := witnesses.acks_replied H.hw ⟨l⟩ hl k.cid fx y hfx hy
    refine ⟨e, he, hs, hsnd, hcid, fun z hz => ?_⟩
    have := phase1.udeps_sup H.hph ⟨l⟩ hl k.cid fx e he z hfx hs (by rw [hsnd]; exact hy) hcid hz
    exact (hsvd z).trans this

/-- Propositions 17 and 18: every proposal other than `Nop` has a root. By induction on the
ballot, through how the proposal was chosen. -/
theorem root_ac (g : GW) (H : Inv g) :
    ∀ (n : Nat) (l : MachineRef) (k : tKey) (d : tAc), is_Replica l g →
      (g.machines l).fields.Replica_ac.get k = some d → k.bal.toNat ≤ n → d.cmd ≠ 1 →
      Root g k.cid d.cmd d.deps := by
  intro n
  induction n using Nat.strongRecOn with
  | _ n ih =>
    intro l k d hl hd hn hd1
    have hown := owners.ac_owner H.ho ⟨l⟩ hl k (mem_of_get hd)
    by_cases hb0 : k.bal = 0
    · exact Or.inl (root_slow g H l hl k d hd hb0)
    · obtain ⟨a, ha⟩ := get_of_mem (owners.ac_recovery H.ho ⟨l⟩ hl k (mem_of_get hd) hb0)
      have hst3 := stages.ac_ended H.hstg ⟨l⟩ hl k a ha (mem_of_get hd)
      have hrange := evidence.out_range H.hev ⟨l⟩ hl k a ha hst3
      -- a committed or accepted answer: an earlier proposal, or the fast path
      have below : ∀ (e : Msg E), is_eRecoverOK e → sent e g →
          (eRecoverOK_payload_of e).cid = k.cid → (eRecoverOK_payload_of e).ballot = k.bal →
          ((eRecoverOK_payload_of e).phase = tPhase.Committed ∨
            (eRecoverOK_payload_of e).phase = tPhase.Accepted) →
          (eRecoverOK_payload_of e).cmd = d.cmd → (eRecoverOK_payload_of e).dep.Equiv d.deps →
          Root g k.cid d.cmd d.deps := by
        intro e he hs hcid hbal hph hcmd hdep
        have hsh := records.recok_abal H.hrec e he hs
        obtain ⟨lv, hlvd⟩ : ∃ lv, lv = leader (eRecoverOK_payload_of e).cid
            (eRecoverOK_payload_of e).abal := ⟨_, rfl⟩
        have hlt : (eRecoverOK_payload_of e).abal.toNat < n := by omega
        rcases hph with hph | hph
        · have hlv : is_Replica lv g := (config.replicas_kind H.hc _).mp
            (hlvd ▸ reported.reply_committed_leader H.hrp e he hs hph)
          cases hgd : (g.machines lv).fields.Replica_ac.get
              { cid := (eRecoverOK_payload_of e).cid, bal := (eRecoverOK_payload_of e).abal } with
          | some d' =>
            have hv := reported.reply_committed_slow H.hrp e he ⟨lv⟩ hlv d' hs hph hgd
            have hvd := reported.reply_committed_slow_deps H.hrp e he ⟨lv⟩ hlv d' hs hph hgd
            have hr : Root g (eRecoverOK_payload_of e).cid d'.cmd d'.deps :=
              ih _ hlt lv _ d' hlv hgd (Nat.le_refl _) (by rw [hv.2, hcmd]; exact hd1)
            rw [hcid] at hr
            exact hr.of_same ⟨hv.2.trans hcmd, fun x => (hvd x).trans (hdep x)⟩
          | none =>
            obtain ⟨h0, hmem⟩ := reported.reply_committed_fast_known H.hrp e he ⟨lv⟩ hlv hs
              hph hlvd (not_mem_of_get_none hgd)
            obtain ⟨fx, hfx⟩ := get_of_mem hmem
            have hv := reported.reply_committed_fast H.hrp e he ⟨lv⟩ hlv fx hs hph
              (not_mem_of_get_none hgd) h0 hfx
            have hvd := reported.reply_committed_fast_deps H.hrp e he ⟨lv⟩ hlv fx hs hph
              (not_mem_of_get_none hgd) h0 hfx
            have hr := root_fast g H lv hlv _ fx hfx (phase1.pa_fast H.hph ⟨lv⟩ hlv _ fx hfx hv.1)
            rw [hcid] at hr
            exact Or.inl (hr.of_same ⟨hv.2.trans hcmd, fun x => (hvd x).trans (hdep x)⟩)
        · have hlv : is_Replica lv g := (config.replicas_kind H.hc _).mp
            (hlvd ▸ accepted.reply_accepted_leader H.hacc e he hs hph)
          have hmem := accepted.reply_accepted_proposed H.hacc e he ⟨lv⟩ hlv hs hph hlvd
          obtain ⟨d', hgd⟩ := get_of_mem hmem
          have hv := accepted.reply_accepted_value H.hacc e he ⟨lv⟩ hlv d' hs hph hgd
          have hvd := accepted.reply_accepted_deps H.hacc e he ⟨lv⟩ hlv d' hs hph hgd
          have hr : Root g (eRecoverOK_payload_of e).cid d'.cmd d'.deps :=
            ih _ hlt lv _ d' hlv hgd (Nat.le_refl _) (by rw [hv, hcmd]; exact hd1)
          rw [hcid] at hr
          exact hr.of_same ⟨hv.trans hcmd, fun x => (hvd x).trans (hdep x)⟩
      -- the answer kept at lines 54 and 55
      have kept : (a.com = true ∨ a.acc = true) → d.cmd = a.vcmd → d.deps.Equiv a.vdeps →
          Root g k.cid d.cmd d.deps := by
        intro hca h1 h2
        have hvm := recovery.rc_vfrom H.hrcv ⟨l⟩ hl k a ha hca
        obtain ⟨e3, he3, hs3, hsnd3, hin3, hb3⟩ := witnesses.rc_replied H.hw ⟨l⟩ hl k a a.vfrom ha hvm
        obtain ⟨-, hc3, hcom3, hacc3⟩ :=
          recovery.rc_v H.hrcv ⟨l⟩ hl k a e3 he3 ha hca hs3 hsnd3 hin3 hb3
        have hd3 := recovery.rc_v_deps H.hrcv ⟨l⟩ hl k a e3 he3 ha hca hs3 hsnd3 hin3 hb3
        refine below e3 he3 hs3 hin3 hb3 ?_ (hc3.trans h1.symm)
          (fun y => (hd3 y).trans (h2 y).symm)
        cases hc : a.com with
        | true => exact Or.inl (hcom3 hc)
        | false => exact Or.inr (hacc3 hc)
      -- the late answer of lines 77 and 78
      have late : a.late = true →
          (a.lphase = tPhase.Committed ∨ a.lphase = tPhase.Accepted) → d.cmd = a.lcmd →
          d.deps.Equiv a.ldeps → Root g k.cid d.cmd d.deps := by
        intro hlt hph h1 h2
        obtain ⟨e, he, hs, hsnd, hcid, hbal⟩ := witnesses.rc_lfrom H.hw ⟨l⟩ hl k a ha hlt
        obtain ⟨hp, hc3⟩ := recovery.rc_l H.hrcv ⟨l⟩ hl k a e he ha hlt hs hsnd hcid hbal
        have hd3 := recovery.rc_l_deps H.hrcv ⟨l⟩ hl k a e he ha hlt hs hsnd hcid hbal
        exact below e he hs hcid hbal (by rw [hp]; exact hph) (hc3.trans h1.symm)
          (fun y => (hd3 y).trans (h2 y).symm)
      -- validated, at lines 64 and 73
      have valid : (a.out = 64 ∨ a.out = 73) → Root g k.cid d.cmd d.deps := by
        intro hout
        have h1 := validated.out_64 H.hvd ⟨l⟩ hl k a d ha hd hout
        have h2 := validated.out_64_deps H.hvd ⟨l⟩ hl k a d ha hd hout
        exact Or.inr ⟨l, k, a, hl, ha, rfl, hst3, hout, h1, h2⟩
      rcases hrange with h | h | h | h | h | h | h | h | h | h | h | h | h
      · obtain ⟨hc, -, h1⟩ := outcomes.out_54 H.hout ⟨l⟩ hl k a d ha hd h
        exact kept (Or.inl hc) h1 (outcomes.out_54_deps H.hout ⟨l⟩ hl k a d ha hd h)
      · obtain ⟨-, hc, h1⟩ := outcomes.out_55 H.hout ⟨l⟩ hl k a d ha hd h
        exact kept (Or.inr hc) h1 (outcomes.out_55_deps H.hout ⟨l⟩ hl k a d ha hd h)
      · exact absurd (outcomes.out_56 H.hout ⟨l⟩ hl k a d ha hd h).2.2.2 hd1
      · exact valid (Or.inl h)
      · exact absurd (validated.out_65 H.hvd ⟨l⟩ hl k a d ha hd h).2 hd1
      · exact absurd (validated.out_66 H.hvd ⟨l⟩ hl k a d ha hd h).2.2 hd1
      · exact absurd (validated.out_71 H.hvd ⟨l⟩ hl k a d ha hd h).2 hd1
      · exact valid (Or.inr h)
      · exact absurd (validated.out_75 H.hvd ⟨l⟩ hl k a d ha hd h).2.2.2 hd1
      · obtain ⟨hlt, hp, -, h1⟩ := belated.out_77 H.hbl ⟨l⟩ hl k a d ha hd h
        exact late hlt (Or.inl hp) h1 (belated.out_77_deps H.hbl ⟨l⟩ hl k a d ha hd h)
      · obtain ⟨hlt, hp, h1⟩ := belated.out_78 H.hbl ⟨l⟩ hl k a d ha hd h
        exact late hlt (Or.inr hp) h1 (belated.out_78_deps H.hbl ⟨l⟩ hl k a d ha hd h)
      · exact absurd (belated.out_79 H.hbl ⟨l⟩ hl k a d ha hd h).2.2.2 hd1
      · exact absurd (outcomes.out_80 H.hout ⟨l⟩ hl k a d ha hd h).2.2.2.1 hd1

/-- A value with a root is of `i`'s initial payload, and has `i`'s initial dependencies. -/
theorem root_init (g : GW) (H : Inv g) (i : tId) (c : Int) (D : PSet tId) (h : Root g i c D) :
    ∃ (l0 : MachineRef) (f : tPa), is_Replica l0 g ∧
      (g.machines l0).fields.Replica_pa.get i = some f ∧ c = f.cmd ∧ ∀ z, z ∈ f.deps → z ∈ D := by
  rcases h with ⟨l0, f, Q, hl0, hf, hc, -, hQ, hv⟩ | ⟨l2, k, a, hl2, ha, hk, hst, hout, hs⟩
  · refine ⟨l0, f, hl0, hf, hc, fun z hz => ?_⟩
    obtain ⟨y, hy⟩ := exists_mem_of_card Q (Int.le_trans (qsize_pos g H) hQ)
    obtain ⟨e, he, hse, -, hcid, hd⟩ := hv y hy
    exact hd z (ordering.preok_init H.hord e he ⟨l0⟩ hl0 f z hse (by rw [hcid]; exact hf) hz)
  · obtain ⟨-, -, -, hpany, -⟩ := evidence.out_val H.hev ⟨l2⟩ hl2 k a ha hst
      (by omega) (by omega) (by omega) (by omega)
    have hrep := candidates.rc_cand_rep H.hcnd ⟨l2⟩ hl2 k a ha hpany
    have hl0 : is_Replica k.cid.rep g := (config.replicas_kind H.hc _).mp hrep
    obtain ⟨f, hf⟩ :=
      get_of_mem (candidates.rc_cand_sub H.hcnd ⟨l2⟩ hl2 ⟨k.cid.rep⟩ hl0 k a ha hpany rfl)
    have hv1 := candidates.rc_cand H.hcnd ⟨l2⟩ hl2 ⟨k.cid.rep⟩ hl0 k a f ha hpany hf
    have hv2 := candidates.rc_cand_deps H.hcnd ⟨l2⟩ hl2 ⟨k.cid.rep⟩ hl0 k a f ha hpany hf
    exact ⟨k.cid.rep, f, hl0, by rw [← hk]; exact hf, hs.1.trans hv1,
      fun z hz => (hs.2 z).trans ((hv2 z).trans hz)⟩

/-! ## Decided values agree -/

/-- `(c, D)` is the value of every decided proposal for `i`, and of its fast path. -/
def Final (g : GW) (i : tId) (c : Int) (D : PSet tId) : Prop :=
  (∀ (l : MachineRef) (k : tKey) (d : tAc), is_Replica l g →
    (g.machines l).fields.Replica_ac.get k = some d → k.cid = i → d.done = true →
    Same c D d.cmd d.deps) ∧
  (∀ (l : MachineRef) (f : tPa), is_Replica l g →
    (g.machines l).fields.Replica_pa.get i = some f → f.fast = true → Same c D f.cmd f.deps)

theorem Final.of_same {g : GW} {i : tId} {c1 c2 : Int} {D1 D2 : PSet tId} (h : Final g i c1 D1)
    (hs : Same c2 D2 c1 D1) : Final g i c2 D2 :=
  ⟨fun l k d hl hd hk hdn => hs.trans (h.1 l k d hl hd hk hdn),
   fun l f hl hf hfa => hs.trans (h.2 l f hl hf hfa)⟩

theorem final_done (g : GW) (H : Inv g) (hS : safety g) (l1 : MachineRef) (hl1 : is_Replica l1 g)
    (k1 : tKey) (a1 : tAc) (hac : (g.machines l1).fields.Replica_ac.get k1 = some a1)
    (hd1 : a1.done = true) : Final g k1.cid a1.cmd a1.deps := by
  refine ⟨fun l k d hl hd hk hdn => decided_agree g H hS l1 hl1 k1 a1 hac hd1 l hl k d hd hdn
    hk.symm, fun l f hl hf hfa => ?_⟩
  have := safety.fast_proposed hS ⟨l⟩ hl ⟨l1⟩ hl1 k1.cid k1 f a1 hf hfa hac rfl
  exact Same.symm ⟨this.1, this.2⟩

theorem final_fast (g : GW) (H : Inv g) (hS : safety g) (l0 : MachineRef) (hl0 : is_Replica l0 g)
    (i : tId) (f : tPa) (hf : (g.machines l0).fields.Replica_pa.get i = some f)
    (hfa : f.fast = true) : Final g i f.cmd f.deps := by
  refine ⟨fun l k d hl hd hk _ => ?_, fun l f' hl hf' _ => ?_⟩
  · have := safety.fast_proposed hS ⟨l0⟩ hl0 ⟨l⟩ hl i k f d hf hfa hd hk
    exact ⟨this.1, this.2⟩
  · have ho1 := owners.pa_owner H.ho ⟨l⟩ hl i (mem_of_get hf')
    have ho2 := owners.pa_owner H.ho ⟨l0⟩ hl0 i (mem_of_get hf)
    have : l = l0 := ho1.trans ho2.symm
    subst this
    rw [hf] at hf'
    cases hf'
    exact Same.rfl

/-- A committed record has a decided value, with a root unless it is `Nop`. -/
theorem committed_value (g : GW) (H : Inv g) (hS : safety g) (q : MachineRef) (hq : is_Replica q g)
    (i : tId) (r : tRec) (hr : (g.machines q).fields.Replica_st.get i = some r)
    (hc : r.phase = tPhase.Committed) :
    Final g i r.cmd r.dep ∧ (r.cmd ≠ 1 → Root g i r.cmd r.dep) := by
  obtain ⟨lv, hlvd⟩ : ∃ lv, lv = leader i r.abal := ⟨_, rfl⟩
  have hlv : is_Replica lv g :=
    (config.replicas_kind H.hc _).mp (hlvd ▸ committed.committed_leader H.hcd ⟨q⟩ hq i r hr hc)
  cases hgd : (g.machines lv).fields.Replica_ac.get { cid := i, bal := r.abal } with
  | some d =>
    have hv := committed.committed_slow H.hcd ⟨q⟩ hq ⟨lv⟩ hlv i r d hr hc hgd
    have hvd := committed.committed_slow_deps H.hcd ⟨q⟩ hq ⟨lv⟩ hlv i r d hr hc hgd
    have hs : Same d.cmd d.deps r.cmd r.dep := ⟨hv.2, hvd⟩
    refine ⟨(final_done g H hS lv hlv _ d hgd hv.1).of_same hs.symm, fun h1 => ?_⟩
    have hroot : Root g i d.cmd d.deps :=
      root_ac g H _ lv _ d hlv hgd (Nat.le_refl _) (by rw [hv.2]; exact h1)
    exact hroot.of_same hs
  | none =>
    obtain ⟨h0, hmem⟩ := committed.committed_fast_known H.hcd ⟨q⟩ hq ⟨lv⟩ hlv i r hr hc hlvd
      (not_mem_of_get_none hgd)
    obtain ⟨f, hf⟩ := get_of_mem hmem
    have hv := committed.committed_fast H.hcd ⟨q⟩ hq ⟨lv⟩ hlv i r f hr hc
      (not_mem_of_get_none hgd) h0 hf
    have hvd := committed.committed_fast_deps H.hcd ⟨q⟩ hq ⟨lv⟩ hlv i r f hr hc
      (not_mem_of_get_none hgd) h0 hf
    have hs : Same f.cmd f.deps r.cmd r.dep := ⟨hv.2, hvd⟩
    refine ⟨(final_fast g H hS lv hlv i f hf hv.1).of_same hs.symm, fun _ => ?_⟩
    exact Or.inl ((root_fast g H lv hlv i f hf (phase1.pa_fast H.hph ⟨lv⟩ hlv i f hf hv.1)).of_same hs)

/-! ## A decision named by an `AcceptOK` -/

/-- The proposal for `j` at ballot `b` is decided, with `Nop` or with dependencies that have `i`
(the conclusion of `vdecided` and `vorder`). -/
def DoneHas (g : GW) (j : tId) (b : Int) (i : tId) : Prop :=
  ∀ (ld : Replica), is_Replica ld.ref g → ∀ (d : tAc),
    (g.machines ld.ref).fields.Replica_ac[({ cid := j, bal := b } : tKey)]? = some d →
    d.done = true ∧ (d.cmd = 1 ∨ i ∈ d.deps)

def JDec (g : GW) (j i : tId) : Prop :=
  ∃ e, is_eAcceptOK e ∧ sent e g ∧ (eAcceptOK_payload_of e).cid = j ∧
    DoneHas g j (eAcceptOK_payload_of e).ballot i

/-- What the decision of `j` named by an `AcceptOK` says about the value `(c, D)` every
decision of `j` has. -/
theorem jdec_use (g : GW) (H : Inv g) (hva : vacc g) (j i : tId) (c : Int) (D : PSet tId)
    (hfin : Final g j c D) (hc : c ≠ 1) (hJ : JDec g j i) : i ∈ D := by
  obtain ⟨e, he, hs, hcid, hdone⟩ := hJ
  have hl : is_Replica (leader (eAcceptOK_payload_of e).cid (eAcceptOK_payload_of e).ballot) g :=
    (config.replicas_kind H.hc _).mp (vacc.acceptok_leader hva e he hs)
  obtain ⟨d, hd⟩ := get_of_mem (vacc.acceptok_proposed hva e he ⟨_⟩ hl hs rfl)
  rw [hcid] at hd hl
  obtain ⟨hdn, hP⟩ := hdone ⟨_⟩ hl d hd
  have hsm := hfin.1 _ _ d hl hd rfl hdn
  rcases hP with h1 | h2
  · exact absurd (hsm.1.trans h1) hc
  · exact (hsm.2 i).trans h2

/-- A committed record of `j` with `Nop`, or with dependencies that have `i`: the decision
behind it, named by an `AcceptOK`, unless `j`'s initial dependencies have `i`. -/
theorem jdec_of_committed (g : GW) (H : Inv g) (q : MachineRef) (hq : is_Replica q g) (j i : tId)
    (r : tRec) (hr : (g.machines q).fields.Replica_st.get j = some r)
    (hc : r.phase = tPhase.Committed) (hP : r.cmd = 1 ∨ i ∈ r.dep)
    (hni : ∀ (lj : MachineRef) (fj : tPa), is_Replica lj g →
      (g.machines lj).fields.Replica_pa.get j = some fj → ¬ i ∈ fj.deps) :
    JDec g j i := by
  obtain ⟨lv, hlvd⟩ : ∃ lv, lv = leader j r.abal := ⟨_, rfl⟩
  have hlv : is_Replica lv g :=
    (config.replicas_kind H.hc _).mp (hlvd ▸ committed.committed_leader H.hcd ⟨q⟩ hq j r hr hc)
  -- the fast path's value is not `Nop`, and has the initial dependencies
  have nofast : ∀ (l0 : MachineRef) (f : tPa), is_Replica l0 g →
      (g.machines l0).fields.Replica_pa.get j = some f → Same f.cmd f.deps r.cmd r.dep → False := by
    intro l0 f hl0 hf hs
    have h1 := (records.pa_cmd H.hrec ⟨l0⟩ hl0 j f hf).2
    rcases hP with h | h
    · exact h1 (hs.1.trans h)
    · exact hni l0 f hl0 hf ((hs.2 i).trans h)
  cases hgd : (g.machines lv).fields.Replica_ac.get { cid := j, bal := r.abal } with
  | some d =>
    have hv := committed.committed_slow H.hcd ⟨q⟩ hq ⟨lv⟩ hlv j r d hr hc hgd
    have hvd := committed.committed_slow_deps H.hcd ⟨q⟩ hq ⟨lv⟩ hlv j r d hr hc hgd
    have hs : Same d.cmd d.deps r.cmd r.dep := ⟨hv.2, hvd⟩
    rcases done_root g H _ lv _ d hlv hgd hv.1 (Nat.le_refl _) with
      ⟨l0, k0, d0, h1, h2, h3, h4, -, h6, h7⟩ | ⟨l0, f, h1, h2, -, h4⟩
    · -- a decision that a quorum accepted: an `AcceptOK` of its ballot
      obtain ⟨y, hy⟩ := exists_mem_of_card d0.acks (Int.le_trans (qsize_pos g H) h6)
      obtain ⟨e, he, hse, -, hcid, hbal⟩ := witnesses.ac_replied H.hw ⟨l0⟩ h1 k0 d0 y h2 hy
      have hs0 : Same d0.cmd d0.deps r.cmd r.dep := h7.trans hs
      refine ⟨e, he, hse, hcid.trans h4, ?_⟩
      intro ld hld d' hd'
      have hk : ({ cid := j, bal := (eAcceptOK_payload_of e).ballot } : tKey) = k0 := by
        have h4' : k0.cid = j := h4
        rw [hbal, ← h4']
      rw [hk] at hd'
      have ho1 := (owners.ac_owner H.ho ⟨ld.ref⟩ hld k0 (mem_of_get hd')).2
      have ho2 := (owners.ac_owner H.ho ⟨l0⟩ h1 k0 (mem_of_get h2)).2
      have hld' : ld.ref = l0 := ho1.trans ho2.symm
      have hd'' : (g.machines l0).fields.Replica_ac.get k0 = some d' := by rw [← hld']; exact hd'
      rw [h2] at hd''
      cases hd''
      refine ⟨h3, ?_⟩
      rcases hP with h | h
      · exact Or.inl (hs0.1.trans h)
      · exact Or.inr ((hs0.2 i).trans h)
    · exact absurd (nofast l0 f h1 h2 (h4.trans hs)) id
  | none =>
    exfalso
    obtain ⟨h0, hmem⟩ := committed.committed_fast_known H.hcd ⟨q⟩ hq ⟨lv⟩ hlv j r hr hc hlvd
      (not_mem_of_get_none hgd)
    obtain ⟨f, hf⟩ := get_of_mem hmem
    have hv := committed.committed_fast H.hcd ⟨q⟩ hq ⟨lv⟩ hlv j r f hr hc
      (not_mem_of_get_none hgd) h0 hf
    have hvd := committed.committed_fast_deps H.hcd ⟨q⟩ hq ⟨lv⟩ hlv j r f hr hc
      (not_mem_of_get_none hgd) h0 hf
    exact nofast lv f hlv hf ⟨hv.2, hvd⟩

/-! ## A recovery that validated -/

/-- What a recovery that proposed at line 64 or 73 heard from its quorum. -/
theorem root2_facts (g : GW) (H : Inv g) (hvr : vrc g) (hvw : vwitness g) (l2 : MachineRef)
    (hl2 : is_Replica l2 g) (k : tKey) (a : tRc)
    (ha : (g.machines l2).fields.Replica_rc.get k = some a) (hst : a.stage = 3)
    (hout : a.out = 64 ∨ a.out = 73) :
    (∀ y, y ∈ a.vacks → y ∈ replicas) ∧ qsize ≤ (a.vacks.card : Int) ∧
    (∀ y, y ∈ a.vacks → ∃ v, is_eValidateOK v ∧ sent v g ∧ (eValidateOK_payload_of v).sender = y ∧
      (eValidateOK_payload_of v).cid = k.cid ∧ ∀ z : tInv, z ∈ (eValidateOK_payload_of v).inv → z ∈ a.inv) ∧
    ∃ (l0 : MachineRef) (f : tPa), is_Replica l0 g ∧
      (g.machines l0).fields.Replica_pa.get k.cid = some f ∧ a.pcmd = f.cmd ∧ a.pdeps.Equiv f.deps := by
  refine ⟨fun y hy => senders.rc_acks H.hsd ⟨l2⟩ hl2 k a y ha (vrc.rc_vacks hvr ⟨l2⟩ hl2 k a y ha hy),
    ?_, ?_, ?_⟩
  · have h1 := vrc.rc_vquorum hvr ⟨l2⟩ hl2 k a ha (Or.inr ⟨hst, hout⟩)
    have h2 := evidence.rc_quorum H.hev ⟨l2⟩ hl2 k a ha (by omega)
    omega
  · intro y hy
    obtain ⟨v, hv, hsv, hsnd, hcid, -, hinv⟩ := vwitness.vacks_replied hvw ⟨l2⟩ hl2 k a y ha hy
    exact ⟨v, hv, hsv, hsnd, hcid, hinv⟩
  · obtain ⟨-, -, -, hpany, -⟩ := evidence.out_val H.hev ⟨l2⟩ hl2 k a ha hst
      (by omega) (by omega) (by omega) (by omega)
    have hrep := candidates.rc_cand_rep H.hcnd ⟨l2⟩ hl2 k a ha hpany
    have hl0 : is_Replica k.cid.rep g := (config.replicas_kind H.hc _).mp hrep
    obtain ⟨f, hf⟩ :=
      get_of_mem (candidates.rc_cand_sub H.hcnd ⟨l2⟩ hl2 ⟨k.cid.rep⟩ hl0 k a ha hpany rfl)
    exact ⟨k.cid.rep, f, hl0, hf, candidates.rc_cand H.hcnd ⟨l2⟩ hl2 ⟨k.cid.rep⟩ hl0 k a f ha hpany hf,
      candidates.rc_cand_deps H.hcnd ⟨l2⟩ hl2 ⟨k.cid.rep⟩ hl0 k a f ha hpany hf⟩

/-- An entry the recovery kept, of a command `j`: the recovery proposed at line 73, and `j` was
decided with `Nop` or with dependencies that have the recovered command, unless `j`'s initial
dependencies have it. -/
theorem root2_entry (g : GW) (hvr : vrc g) (hvd : vdecided g) (l2 : MachineRef)
    (hl2 : is_Replica l2 g) (k : tKey) (a : tRc)
    (ha : (g.machines l2).fields.Replica_rc.get k = some a) (hst : a.stage = 3)
    (hout : a.out = 64 ∨ a.out = 73) (y : tInv) (hy : y ∈ a.inv) (lj : MachineRef) (fj : tPa)
    (hlj : is_Replica lj g) (hfj : (g.machines lj).fields.Replica_pa.get y.cid = some fj)
    (hni : ¬ k.cid ∈ fj.deps) :
    JDec g y.cid k.cid := by
  have h73 : a.out = 73 := by
    rcases hout with h | h
    · exact absurd hy (vrc.out_64_none hvr ⟨l2⟩ hl2 k a y ha hst h)
    · exact h
  obtain ⟨e, he, hs, hcid, hd⟩ :=
    vdecided.out_73_decided hvd ⟨l2⟩ hl2 k a y ⟨lj⟩ hlj fj ha hst h73 hy hfj hni
  exact ⟨e, he, hs, hcid, hd⟩

/-! ## Visibility -/

/-- The lemmas the argument for Visibility uses, besides `Inv`. -/
structure VInv (g : GW) : Prop where
  hva : vacc g
  hvv : vval g
  hvr : vrc g
  hvw : vwitness g
  hvd : vdecided g
  hvo : vorder g

/-- The conclusion of each case, from what line 86 left: the decision of `j` names `i`, unless
`j`'s initial dependencies have it. -/
theorem from_jdec (g : GW) (H : Inv g) (hva : vacc g) (j i : tId) (c' : Int) (D' : PSet tId)
    (hroot : Root g j c' D') (hfin : Final g j c' D') (hc : c' ≠ 1)
    (hJ : ∀ (lj : MachineRef) (fj : tPa), is_Replica lj g →
      (g.machines lj).fields.Replica_pa.get j = some fj → ¬ i ∈ fj.deps → JDec g j i) :
    i ∈ D' := by
  obtain ⟨l0, f, hl0, hf, -, hsub⟩ := root_init g H j c' D' hroot
  by_cases hin : i ∈ f.deps
  · exact hsub i hin
  · exact jdec_use g H hva j i c' D' hfin hc (hJ l0 f hl0 hf hin)

/-- One value validated, the other of a quorum of `PreAcceptOK`s. -/
theorem vis_mixed (g : GW) (H : Inv g) (V : VInv g) (i j : tId) (hne : i ≠ j) (c : Int)
    (D : PSet tId) (c' : Int) (D' : PSet tId)
    (hr1 : Root2 g i c D) (_hf1 : Final g i c D) (_hc1 : c ≠ 1)
    (hr2 : Root1 g j c' D') (hf2 : Final g j c' D') (hc2 : c' ≠ 1)
    (hconf : conflicts c c' = true) : i ∈ D' ∨ j ∈ D := by
  obtain ⟨l2, k, a, hl2, ha, hk, hst, hout, hs⟩ := hr1
  obtain ⟨hsub, hq, hwit, li, fi, hli, hfi, hpc, hpd⟩ := root2_facts g H V.hvr V.hvw l2 hl2 k a ha hst hout
  obtain ⟨lj, fj, Q, hlj, hfj, hcj, hQsub, hQ, hvot⟩ := hr2
  obtain ⟨y, hy1, hy2⟩ := quorums_meet g H a.vacks Q hsub hQsub hq hQ
  obtain ⟨v, hv, hsv, hsndv, hcidv, hinv⟩ := hwit y hy1
  obtain ⟨p, hp, hsp, hsndp, hcidp, hdp⟩ := hvot y hy2
  rw [hk] at hcidv hfi
  -- what line 86 told `i`'s recovery at `y`
  have hci : c = fi.cmd := hs.1.trans hpc
  have hdi : ∀ z, z ∈ fi.deps → z ∈ D := fun z hz => (hs.2 z).trans ((hpd z).trans hz)
  by_cases h1 : i ∈ (ePreAcceptOK_payload_of p).deps
  · exact Or.inl (hdp i h1)
  by_cases h2 : j ∈ fi.deps
  · exact Or.inr (hdi j h2)
  have hroot2 : Root g j c' D' := Or.inl ⟨lj, fj, Q, hlj, hfj, hcj, hQsub, hQ, hvot⟩
  by_cases h3 : ∃ z : tInv, z ∈ (eValidateOK_payload_of v).inv ∧ z.cid = j
  · obtain ⟨z, hz, hzc⟩ := h3
    refine Or.inl (from_jdec g H V.hva j i c' D' hroot2 hf2 hc2 fun lj' fj' hlj' hfj' hni => ?_)
    have := root2_entry g V.hvr V.hvd l2 hl2 k a ha hst hout z (hinv z hz) lj' fj' hlj'
      (by rw [hzc]; exact hfj') (by rw [hk]; exact hni)
    rw [hzc, hk] at this
    exact this
  · refine Or.inl (from_jdec g H V.hva j i c' D' hroot2 hf2 hc2 fun _ _ _ _ _ => ?_)
    have := vorder.validated_preok V.hvo v hv p hp ⟨li⟩ hli ⟨lj⟩ hlj fi fj hsv hsp
      (hsndv.trans hsndp.symm) (by rw [hcidv, hcidp]; exact hne)
      (by rw [hcidv]; exact hfi) (by rw [hcidp]; exact hfj)
      (by rw [← hci, ← hcj]; exact hconf) (by rw [hcidv]; exact h1) (by rw [hcidp]; exact h2)
      ((invHas_false _ _).mpr fun z hz hzc => h3 ⟨z, hz, by rw [hzc, hcidp]⟩)
    obtain ⟨e, he, hse, hcide, hd⟩ := this
    rw [hcidp] at hcide hd
    refine ⟨e, he, hse, hcide, fun ld hld d hd' => ?_⟩
    have := hd ld hld d hd'
    rw [hcidv] at this
    exact this

/-- Both values validated. -/
theorem vis_valid (g : GW) (H : Inv g) (V : VInv g) (i j : tId) (hne : i ≠ j) (c : Int)
    (D : PSet tId) (c' : Int) (D' : PSet tId)
    (hr1 : Root2 g i c D) (hf1 : Final g i c D) (hc1 : c ≠ 1)
    (hr2 : Root2 g j c' D') (hf2 : Final g j c' D') (hc2 : c' ≠ 1)
    (hconf : conflicts c c' = true) : i ∈ D' ∨ j ∈ D := by
  have hroot1 : Root g i c D := Or.inr hr1
  have hroot2 : Root g j c' D' := Or.inr hr2
  obtain ⟨l2, k, a, hl2, ha, hk, hst, hout, hs⟩ := hr1
  obtain ⟨l2', k', a', hl2', ha', hk', hst', hout', hs'⟩ := hr2
  obtain ⟨hsub, hq, hwit, li, fi, hli, hfi, hpc, hpd⟩ := root2_facts g H V.hvr V.hvw l2 hl2 k a ha hst hout
  obtain ⟨hsub', hq', hwit', lj, fj, hlj, hfj, hpc', hpd'⟩ :=
    root2_facts g H V.hvr V.hvw l2' hl2' k' a' ha' hst' hout'
  obtain ⟨y, hy1, hy2⟩ := quorums_meet g H a.vacks a'.vacks hsub hsub' hq hq'
  obtain ⟨v, hv, hsv, hsndv, hcidv, hinv⟩ := hwit y hy1
  obtain ⟨w, hw, hsw, hsndw, hcidw, hinw⟩ := hwit' y hy2
  rw [hk] at hcidv hfi
  rw [hk'] at hcidw hfj
  have hci : c = fi.cmd := hs.1.trans hpc
  have hdi : ∀ z, z ∈ fi.deps → z ∈ D := fun z hz => (hs.2 z).trans ((hpd z).trans hz)
  have hcj : c' = fj.cmd := hs'.1.trans hpc'
  have hdj : ∀ z, z ∈ fj.deps → z ∈ D' := fun z hz => (hs'.2 z).trans ((hpd' z).trans hz)
  by_cases h1 : j ∈ fi.deps
  · exact Or.inr (hdi j h1)
  by_cases h2 : i ∈ fj.deps
  · exact Or.inl (hdj i h2)
  by_cases h3 : ∃ z : tInv, z ∈ (eValidateOK_payload_of v).inv ∧ z.cid = j
  · obtain ⟨z, hz, hzc⟩ := h3
    refine Or.inl (from_jdec g H V.hva j i c' D' hroot2 hf2 hc2 fun lj' fj' hlj' hfj' hni => ?_)
    have := root2_entry g V.hvr V.hvd l2 hl2 k a ha hst hout z (hinv z hz) lj' fj' hlj'
      (by rw [hzc]; exact hfj') (by rw [hk]; exact hni)
    rw [hzc, hk] at this
    exact this
  by_cases h4 : ∃ z : tInv, z ∈ (eValidateOK_payload_of w).inv ∧ z.cid = i
  · obtain ⟨z, hz, hzc⟩ := h4
    refine Or.inr (from_jdec g H V.hva i j c D hroot1 hf1 hc1 fun lj' fj' hlj' hfj' hni => ?_)
    have := root2_entry g V.hvr V.hvd l2' hl2' k' a' ha' hst' hout' z (hinw z hz) lj' fj' hlj'
      (by rw [hzc]; exact hfj') (by rw [hk']; exact hni)
    rw [hzc, hk'] at this
    exact this
  have := vorder.validated_pair V.hvo v hv w hw ⟨li⟩ hli ⟨lj⟩ hlj fi fj hsv hsw
    (hsndv.trans hsndw.symm) (by rw [hcidv, hcidw]; exact hne)
    (by rw [hcidv]; exact hfi) (by rw [hcidw]; exact hfj)
    (by rw [← hci, ← hcj]; exact hconf) (by rw [hcidw]; exact h1) (by rw [hcidv]; exact h2)
    ((invHas_false _ _).mpr fun z hz hzc => h3 ⟨z, hz, by rw [hzc, hcidw]⟩)
    ((invHas_false _ _).mpr fun z hz hzc => h4 ⟨z, hz, by rw [hzc, hcidv]⟩)
  obtain ⟨e, he, hse, hor⟩ := this
  rw [hcidv, hcidw] at hor
  rcases hor with ⟨hcide, hd⟩ | ⟨hcide, hd⟩
  · exact Or.inl (jdec_use g H V.hva j i c' D' hf2 hc2 ⟨e, he, hse, hcide, hd⟩)
  · exact Or.inr (jdec_use g H V.hva i j c D hf1 hc1 ⟨e, he, hse, hcide, hd⟩)

/-- Invariant 2 for two decided values: of two commands with conflicting payloads other than
`Nop`, one is among the dependencies of the other. -/
theorem vis_core (g : GW) (H : Inv g) (V : VInv g) (i j : tId) (hne : i ≠ j) (c : Int)
    (D : PSet tId) (c' : Int) (D' : PSet tId)
    (hr1 : Root g i c D) (hf1 : Final g i c D) (hc1 : c ≠ 1)
    (hr2 : Root g j c' D') (hf2 : Final g j c' D') (hc2 : c' ≠ 1)
    (hconf : conflicts c c' = true) : i ∈ D' ∨ j ∈ D := by
  have hsymm : conflicts c' c = true := (conflict_facts.conflicts_symm H.hcf c' c).trans hconf
  rcases hr1 with hr1 | hr1 <;> rcases hr2 with hr2 | hr2
  · -- Invariant 8 at a replica of both quorums
    obtain ⟨l0, f, Q, hl0, hf, hc, hQs, hQ, hv⟩ := hr1
    obtain ⟨l0', f', Q', hl0', hf', hc', hQs', hQ', hv'⟩ := hr2
    obtain ⟨y, hy1, hy2⟩ := quorums_meet g H Q Q' hQs hQs' hQ hQ'
    obtain ⟨p, hp, hsp, hsndp, hcidp, hdp⟩ := hv y hy1
    obtain ⟨p', hp', hsp', hsndp', hcidp', hdp'⟩ := hv' y hy2
    by_cases h : i ∈ (ePreAcceptOK_payload_of p').deps
    · exact Or.inl (hdp' i h)
    · refine Or.inr (hdp j ?_)
      have := ordering.preok_order H.hord p hp p' hp' ⟨l0⟩ hl0 ⟨l0'⟩ hl0' f f' hsp hsp'
        (hsndp.trans hsndp'.symm) (by rw [hcidp]; exact hf) (by rw [hcidp']; exact hf')
        (by rw [← hc, ← hc']; exact hconf) (by rw [hcidp, hcidp']; exact hne)
        (by rw [hcidp]; exact h)
      rw [hcidp'] at this
      exact this
  · exact (vis_mixed g H V j i (Ne.symm hne) c' D' c D hr2 hf2 hc2 hr1 hf1 hc1 hsymm).symm
  · exact vis_mixed g H V i j hne c D c' D' hr1 hf1 hc1 hr2 hf2 hc2 hconf
  · exact vis_valid g H V i j hne c D c' D' hr1 hf1 hc1 hr2 hf2 hc2 hconf

/-- Invariant 2 for two committed records. -/
theorem vis_committed (g : GW) (H : Inv g) (hS : safety g) (V : VInv g) (p : MachineRef)
    (hp : is_Replica p g) (q : MachineRef) (hq : is_Replica q g) (i j : tId) (r1 r2 : tRec)
    (hr1 : (g.machines p).fields.Replica_st.get i = some r1)
    (hr2 : (g.machines q).fields.Replica_st.get j = some r2) (hne : i ≠ j)
    (hc1 : r1.phase = tPhase.Committed) (hc2 : r2.phase = tPhase.Committed)
    (hn1 : r1.cmd ≠ 1) (hn2 : r2.cmd ≠ 1) (hconf : conflicts r1.cmd r2.cmd = true) :
    i ∈ r2.dep ∨ j ∈ r1.dep := by
  obtain ⟨hf1, hroot1⟩ := committed_value g H hS p hp i r1 hr1 hc1
  obtain ⟨hf2, hroot2⟩ := committed_value g H hS q hq j r2 hr2 hc2
  exact vis_core g H V i j hne _ _ _ _ (hroot1 hn1) hf1 hn1 (hroot2 hn2) hf2 hn2 hconf

/-! ## What the steps need

A step that creates a proposal at a key `k` (`k ∉ ac` at its coordinator) does not touch the
decisions `vdecided` and `vorder` name: no `AcceptOK` is of `k` yet. -/

theorem noacc_at (g : GW) (_hc : config g) (hva : vacc g) (dst : MachineRef)
    (hdst : is_Replica dst g) (k : tKey) (hk : ¬ k ∈ (g.machines dst).fields.Replica_ac)
    (hl : dst = leader k.cid k.bal) :
    ∀ e, is_eAcceptOK e → sent e g →
      ¬ ((eAcceptOK_payload_of e).cid = k.cid ∧ (eAcceptOK_payload_of e).ballot = k.bal) := by
  rintro e he hs ⟨h1, h2⟩
  have := vacc.acceptok_proposed hva e he ⟨dst⟩ hdst hs (by rw [h1, h2]; exact hl)
  have h3 : ({ cid := (eAcceptOK_payload_of e).cid, bal := (eAcceptOK_payload_of e).ballot } : tKey)
      = k := by rw [h1, h2]
  rw [h3] at this
  exact hk this

/-- A recovery that has not ended: no `AcceptOK` of its key. -/
theorem noacc_unended (g : GW) (hc : config g) (ho : owners g) (hstg : stages g) (hva : vacc g)
    (dst : MachineRef) (hdst : is_Replica dst g) :
    ∀ (k : tKey) (a : tRc), (g.machines dst).fields.Replica_rc.get k = some a → a.stage ≠ 3 →
      ∀ e, is_eAcceptOK e → sent e g →
        ¬ ((eAcceptOK_payload_of e).cid = k.cid ∧ (eAcceptOK_payload_of e).ballot = k.bal) := by
  intro k a ha hne
  obtain ⟨-, hl, hk⟩ := unended g ho hstg dst hdst k a ha hne
  exact noacc_at g hc hva dst hdst k hk hl

/-- A command whose initial coordinator has not decided: no `AcceptOK` of ballot 0. -/
theorem noacc_slow (g : GW) (hc : config g) (hld : leaders g) (ho : owners g) (hstg : stages g)
    (hva : vacc g) (dst : MachineRef) (hdst : is_Replica dst g) :
    ∀ (i : tId) (f : tPa), (g.machines dst).fields.Replica_pa.get i = some f → f.done = false →
      ∀ e, is_eAcceptOK e → sent e g →
        ¬ ((eAcceptOK_payload_of e).cid = i ∧ (eAcceptOK_payload_of e).ballot = 0) := by
  intro i f hf hnd
  have hk : ¬ ({ cid := i, bal := 0 } : tKey) ∈ (g.machines dst).fields.Replica_ac := fun h => by
    have := (stages.slow_started hstg ⟨dst⟩ hdst i f hf h).1
    rw [hnd] at this; cases this
  have hl : dst = leader ({ cid := i, bal := 0 } : tKey).cid ({ cid := i, bal := 0 } : tKey).bal := by
    show dst = leader i 0
    rw [leaders.leader_zero hld]
    exact owners.pa_owner ho ⟨dst⟩ hdst i (mem_of_get hf)
  exact noacc_at g hc hva dst hdst _ hk hl

/-! ### Steps that change no decision

A decision named by an `AcceptOK` carries over a step that keeps every machine's kind and
proposals, and every message sent. -/

theorem sent_of_log {g : GW} {v : Msg E} {ev : E} (hev : v.ev = ev)
    (h : g.log v.id = some { src := v.src, dst := v.target, ev := ev }) : sent v g := by
  simp only [sent, Msg.packet]; rw [hev]; exact h

theorem log_of_sent {g : GW} {v : Msg E} {ev : E} (hev : v.ev = ev) (h : sent v g) :
    g.log v.id = some { src := v.src, dst := v.target, ev := ev } := by
  simp only [sent, Msg.packet] at h; rw [hev] at h; exact h

/-- A decision carries over. -/
theorem doneHas_frame {g g' : GW} (hst : ∀ r, (g'.machines r).state = (g.machines r).state)
    (hac : ∀ r k, (g'.machines r).fields.Replica_ac.get k = (g.machines r).fields.Replica_ac.get k)
    {j : tId} {b : Int} {i : tId} (h : DoneHas g j b i) : DoneHas g' j b i := by
  intro ld hld d hgd
  have hld' : is_Replica ld.ref g := by
    show (g.machines ld.ref).state = _; rw [← hst]; exact hld
  have hgd' : (g.machines ld.ref).fields.Replica_ac.get ({ cid := j, bal := b } : tKey) = some d := by
    rw [← hac]; exact hgd
  exact h ld hld' d hgd'

/-- The decision `vorder` names carries over. -/
theorem jdec_frame {g g' : GW} (hst : ∀ r, (g'.machines r).state = (g.machines r).state)
    (hac : ∀ r k, (g'.machines r).fields.Replica_ac.get k = (g.machines r).fields.Replica_ac.get k)
    (hkeep : ∀ id p, g.log id = some p → g'.log id = some p) {j i : tId} (h : JDec g j i) :
    JDec g' j i := by
  obtain ⟨e, he, hs, hcid, hd⟩ := h
  exact ⟨e, he, hkeep _ _ hs, hcid, doneHas_frame hst hac hd⟩

/-! ### Line 86 at a replica `dst` that validates `i` with the payload `c` and dependencies
`D`, the initial ones of `i` -/

/-- A command `j` that `dst` pre-accepted or validated before (its record has an initial
payload), with an initial payload conflicting with `i`'s: `j` gets an entry, or is among `D`,
or its initial dependencies have `i`, or its decision named by an `AcceptOK` has `Nop` or `i`. -/
theorem line86 (g : GW) (H : Inv g) (dst : MachineRef) (hdst : is_Replica dst g) (i : tId)
    (c : Int) (D : PSet tId) (li : MachineRef) (fi : tPa) (_hli : is_Replica li g)
    (_hfi : (g.machines li).fields.Replica_pa.get i = some fi) (hc : c = fi.cmd)
    (hD : D.Equiv fi.deps) (j : tId) (lj : MachineRef) (fj : tPa) (hlj : is_Replica lj g)
    (hfj : (g.machines lj).fields.Replica_pa.get j = some fj) (hne : j ≠ i)
    (r : tRec) (hr : (g.machines dst).fields.Replica_st.get j = some r) (hinit : r.initCmd ≠ 0)
    (hconf : conflicts fi.cmd fj.cmd = true) (hni : ¬ i ∈ fj.deps) (hnj : ¬ j ∈ fi.deps)
    (hnin : ∀ y, y ∈ invalidators (g.machines dst).fields.Replica_st i c D → y.cid ≠ j) :
    JDec g j i := by
  have hiv := inits.init_value H.hini ⟨dst⟩ hdst ⟨lj⟩ hlj j r fj hr hinit hfj
  have hid := inits.init_deps H.hini ⟨dst⟩ hdst ⟨lj⟩ hlj j r fj hr hinit hfj
  -- every record of `j`'s initial coordinator has `fj`
  have hni' : ∀ (lj' : MachineRef) (fj' : tPa), is_Replica lj' g →
      (g.machines lj').fields.Replica_pa.get j = some fj' → ¬ i ∈ fj'.deps := by
    intro lj' fj' hlj' hfj'
    have ho1 := owners.pa_owner H.ho ⟨lj'⟩ hlj' j (mem_of_get hfj')
    have ho2 := owners.pa_owner H.ho ⟨lj⟩ hlj j (mem_of_get hfj)
    have : lj' = lj := ho1.trans ho2.symm
    subst this
    rw [hfj] at hfj'
    cases hfj'
    exact hni
  by_cases hcom : r.phase = tPhase.Committed
  · -- not an entry: committed with `Nop`, or with dependencies that have `i`
    have hP : r.cmd = 1 ∨ i ∈ r.dep := by
      apply Classical.byContradiction
      intro hn
      have h1 : r.cmd ≠ 1 := fun h => hn (Or.inl h)
      have h2 : ¬ i ∈ r.dep := fun h => hn (Or.inr h)
      have h0 := records.rec_seen H.hrec ⟨dst⟩ hdst j r hr (by rw [hcom]; decide)
      have hv := values.rec_cvalue H.hval ⟨dst⟩ hdst ⟨lj⟩ hlj j r fj hr hfj h0 h1
      refine hnin _ (invalidators_mem _ i c D j r hr ?_) rfl
      refine ⟨hne, fun h => hnj ((hD j).symm.trans h), ?_⟩
      rw [if_pos' hcom]
      exact ⟨h1, h2, by rw [hc, hv]; exact hconf⟩
    exact jdec_of_committed g H dst hdst j i r hr hcom hP hni'
  · exfalso
    refine hnin _ (invalidators_mem _ i c D j r hr ?_) rfl
    refine ⟨hne, fun h => hnj ((hD j).symm.trans h), ?_⟩
    rw [if_neg' hcom]
    exact ⟨hinit, fun h => hni ((hid i).symm.trans h), by rw [hc, hiv]; exact hconf⟩

/-- A command `dst` validated or pre-accepted before has a payload: so a command it pre-accepts
now, with an initial payload conflicting with the first's, depends on it. -/
theorem known_validated (g : GW) (H : Inv g) (dst : MachineRef) (hdst : is_Replica dst g) (i : tId)
    (r : tRec) (hr : (g.machines dst).fields.Replica_st.get i = some r) (hcmd : r.cmd ≠ 0)
    (li : MachineRef) (fi : tPa) (hli : is_Replica li g)
    (hfi : (g.machines li).fields.Replica_pa.get i = some fi) (c : Int) (hc0 : c ≠ 0)
    (hconf : conflicts fi.cmd c = true) : i ∈ conflictIds (g.machines dst).fields.Replica_st c := by
  refine conflictIds_mem _ c i r hr ?_
  by_cases h1 : r.cmd = 1
  · rw [h1]; simp [conflicts, hc0]
  · rw [values.rec_cvalue H.hval ⟨dst⟩ hdst ⟨li⟩ hli i r fi hr hfi hcmd h1]; exact hconf

/-! ### The steps that commit -/

/-- What a step that commits `i` with a value `(c, D)` that has a root and is final needs:
Visibility against every committed record. -/
theorem vis_new (g : GW) (H : Inv g) (hS : safety g) (V : VInv g) (i : tId) (c : Int)
    (D : PSet tId) (hr : Root g i c D) (hf : Final g i c D) :
    ∀ (q : MachineRef) (j : tId) (r2 : tRec), is_Replica q g →
      (g.machines q).fields.Replica_st.get j = some r2 → j ≠ i →
      r2.phase = tPhase.Committed → r2.cmd ≠ 1 → c ≠ 1 →
      (conflicts c r2.cmd = true ∨ conflicts r2.cmd c = true) → i ∈ r2.dep ∨ j ∈ D := by
  intro q j r2 hq hr2 hne hc2 hn2 hn1 hconf
  have hconf' : conflicts c r2.cmd = true := by
    rcases hconf with h | h
    · exact h
    · exact (conflict_facts.conflicts_symm H.hcf c r2.cmd).trans h
  obtain ⟨hf2, hroot2⟩ := committed_value g H hS q hq j r2 hr2 hc2
  exact vis_core g H V i j (Ne.symm hne) c D _ _ hr hf hn1 (hroot2 hn2) hf2 hn2 hconf'

/-- The value of a decided proposal. -/
theorem value_done (g : GW) (H : Inv g) (hS : safety g) (l : MachineRef) (hl : is_Replica l g)
    (k : tKey) (d : tAc) (hd : (g.machines l).fields.Replica_ac.get k = some d)
    (hdn : d.done = true) : Final g k.cid d.cmd d.deps ∧ (d.cmd ≠ 1 → Root g k.cid d.cmd d.deps) :=
  ⟨final_done g H hS l hl k d hd hdn, fun h1 => root_ac g H _ l k d hl hd (Nat.le_refl _) h1⟩

/-- The value of a committed answer to a recovery. -/
theorem value_reply (g : GW) (H : Inv g) (hS : safety g) (e : Msg E) (he : is_eRecoverOK e)
    (hs : sent e g) (hph : (eRecoverOK_payload_of e).phase = tPhase.Committed) :
    Final g (eRecoverOK_payload_of e).cid (eRecoverOK_payload_of e).cmd (eRecoverOK_payload_of e).dep ∧
    ((eRecoverOK_payload_of e).cmd ≠ 1 →
      Root g (eRecoverOK_payload_of e).cid (eRecoverOK_payload_of e).cmd (eRecoverOK_payload_of e).dep) := by
  obtain ⟨lv, hlvd⟩ : ∃ lv, lv = leader (eRecoverOK_payload_of e).cid
      (eRecoverOK_payload_of e).abal := ⟨_, rfl⟩
  have hlv : is_Replica lv g := (config.replicas_kind H.hc _).mp
    (hlvd ▸ reported.reply_committed_leader H.hrp e he hs hph)
  cases hgd : (g.machines lv).fields.Replica_ac.get
      { cid := (eRecoverOK_payload_of e).cid, bal := (eRecoverOK_payload_of e).abal } with
  | some d =>
    have hv := reported.reply_committed_slow H.hrp e he ⟨lv⟩ hlv d hs hph hgd
    have hvd := reported.reply_committed_slow_deps H.hrp e he ⟨lv⟩ hlv d hs hph hgd
    have hsm : Same d.cmd d.deps (eRecoverOK_payload_of e).cmd (eRecoverOK_payload_of e).dep :=
      ⟨hv.2, hvd⟩
    obtain ⟨h1, h2⟩ := value_done g H hS lv hlv _ d hgd hv.1
    exact ⟨h1.of_same hsm.symm, fun hn => (h2 (by rw [hv.2]; exact hn)).of_same hsm⟩
  | none =>
    obtain ⟨h0, hmem⟩ := reported.reply_committed_fast_known H.hrp e he ⟨lv⟩ hlv hs hph hlvd
      (not_mem_of_get_none hgd)
    obtain ⟨f, hf⟩ := get_of_mem hmem
    have hv := reported.reply_committed_fast H.hrp e he ⟨lv⟩ hlv f hs hph
      (not_mem_of_get_none hgd) h0 hf
    have hvd := reported.reply_committed_fast_deps H.hrp e he ⟨lv⟩ hlv f hs hph
      (not_mem_of_get_none hgd) h0 hf
    have hsm : Same f.cmd f.deps (eRecoverOK_payload_of e).cmd (eRecoverOK_payload_of e).dep :=
      ⟨hv.2, hvd⟩
    exact ⟨(final_fast g H hS lv hlv _ f hf hv.1).of_same hsm.symm, fun _ =>
      Or.inl ((root_fast g H lv hlv _ f hf (phase1.pa_fast H.hph ⟨lv⟩ hlv _ f hf hv.1)).of_same hsm)⟩

/-- The value of a `Commit`. -/
theorem value_commit (g : GW) (H : Inv g) (hS : safety g) (e : Msg E) (he : is_eCommit e)
    (hs : sent e g) :
    Final g (eCommit_payload_of e).cid (eCommit_payload_of e).cmd (eCommit_payload_of e).deps ∧
    ((eCommit_payload_of e).cmd ≠ 1 →
      Root g (eCommit_payload_of e).cid (eCommit_payload_of e).cmd (eCommit_payload_of e).deps) := by
  obtain ⟨lv, hlvd⟩ : ∃ lv, lv = leader (eCommit_payload_of e).cid
      (eCommit_payload_of e).ballot := ⟨_, rfl⟩
  have hlv : is_Replica lv g :=
    (config.replicas_kind H.hc _).mp (hlvd ▸ decisions.commit_leader H.hdec e he hs)
  cases hgd : (g.machines lv).fields.Replica_ac.get
      { cid := (eCommit_payload_of e).cid, bal := (eCommit_payload_of e).ballot } with
  | some d =>
    have hv := decisions.commit_slow H.hdec e he ⟨lv⟩ hlv d hs hgd
    have hvd := decisions.commit_slow_deps H.hdec e he ⟨lv⟩ hlv d hs hgd
    have hsm : Same d.cmd d.deps (eCommit_payload_of e).cmd (eCommit_payload_of e).deps :=
      ⟨hv.2, hvd⟩
    obtain ⟨h1, h2⟩ := value_done g H hS lv hlv _ d hgd hv.1
    exact ⟨h1.of_same hsm.symm, fun hn => (h2 (by rw [hv.2]; exact hn)).of_same hsm⟩
  | none =>
    obtain ⟨h0, hmem⟩ := decisions.commit_fast_known H.hdec e he ⟨lv⟩ hlv hs hlvd
      (not_mem_of_get_none hgd)
    obtain ⟨f, hf⟩ := get_of_mem hmem
    have hv := decisions.commit_fast H.hdec e he ⟨lv⟩ hlv f hs (not_mem_of_get_none hgd) h0 hf
    have hvd := decisions.commit_fast_deps H.hdec e he ⟨lv⟩ hlv f hs (not_mem_of_get_none hgd) h0 hf
    have hsm : Same f.cmd f.deps (eCommit_payload_of e).cmd (eCommit_payload_of e).deps :=
      ⟨hv.2, hvd⟩
    exact ⟨(final_fast g H hS lv hlv _ f hf hv.1).of_same hsm.symm, fun _ =>
      Or.inl ((root_fast g H lv hlv _ f hf (phase1.pa_fast H.hph ⟨lv⟩ hlv _ f hf hv.1)).of_same hsm)⟩

/-- The value a quorum accepted, at the step that decides it: final, as no proposal for `i` is
decided at its ballot yet. -/
theorem value_accept (g : GW) (H : Inv g) (hS : safety g) (dst : MachineRef)
    (hdst : is_Replica dst g) (id : tId) (r : tRec) (a1 : tAc)
    (hr : (g.machines dst).fields.Replica_st.get id = some r)
    (ha1 : (g.machines dst).fields.Replica_ac.get { cid := id, bal := r.bal } = some a1)
    (hph : r.phase = tPhase.Accepted) (hnd : a1.done = false)
    (hq : qsize ≤ (a1.acks.card : Int)) :
    Final g id r.cmd r.dep ∧ (r.cmd ≠ 1 → Root g id r.cmd r.dep) := by
  have hagree := commit_agrees g H.hc H.hsd H.hsz H.ho H.hstg H.hrec H.hacc H.hpm H.hrcv H.hrp
    H.hev H.hout H.hw dst hdst _ a1 ha1 hq
  have hown := votes.own_vote H.hvt ⟨dst⟩ hdst { cid := id, bal := r.bal } r (mem_of_get ha1) hr rfl
  have hval := accepted.accepted_value H.hacc ⟨dst⟩ hdst ⟨dst⟩ hdst id r a1 hr hph
    (by rw [hown.1]; exact ha1)
  have hvald := accepted.accepted_deps H.hacc ⟨dst⟩ hdst ⟨dst⟩ hdst id r a1 hr hph
    (by rw [hown.1]; exact ha1)
  have hsm : Same a1.cmd a1.deps r.cmd r.dep := ⟨hval, hvald⟩
  refine ⟨Final.of_same ⟨fun l k d hl hd hk hdn => ?_, fun l f hl hf hfa => ?_⟩ hsm.symm,
    fun hn => (root_ac g H _ dst _ a1 hdst ha1 (Nat.le_refl _) (by rw [hval]; exact hn)).of_same hsm⟩
  · rcases Int.lt_trichotomy k.bal r.bal with h | h | h
    · exact Same.symm (safety.decided_proposed hS ⟨l⟩ hl ⟨dst⟩ hdst k _ d a1 hd hdn ha1 hk h)
    · exfalso
      have hk' : k = { cid := id, bal := r.bal } := by
        cases k; simp only [tKey.mk.injEq]; exact ⟨hk, h⟩
      rw [hk'] at hd
      have ho1 := (owners.ac_owner H.ho ⟨dst⟩ hdst _ (mem_of_get ha1)).2
      have ho2 := (owners.ac_owner H.ho ⟨l⟩ hl _ (mem_of_get hd)).2
      have : l = dst := ho2.trans ho1.symm
      rw [this, ha1] at hd
      cases hd
      rw [hnd] at hdn; cases hdn
    · have := hagree l k d hl hk h hd
      exact this
  · have := safety.fast_proposed hS ⟨l⟩ hl ⟨dst⟩ hdst id _ f a1 hf hfa ha1 rfl
    exact Same.symm ⟨this.1, this.2⟩

/-- The fast path's value, at the step that takes it. -/
theorem value_fast (g : GW) (H : Inv g) (hS : safety g) (dst : MachineRef)
    (hdst : is_Replica dst g) (id : tId) (a : tPa) (r : tRec)
    (ha : (g.machines dst).fields.Replica_pa.get id = some a)
    (hr : (g.machines dst).fields.Replica_st.get id = some r) (hnd : a.done = false)
    (hb : r.bal = 0) (hph : r.phase = tPhase.PreAccepted) (hF : fsize ≤ (a.eqs.card : Int)) :
    Final g id r.cmd r.initDep ∧ Root g id r.cmd r.initDep := by
  obtain ⟨⟨h1, h2⟩, -, hnofast, hfast⟩ :=
    decide_preaccept_key g H hS dst hdst id a r ha hr hnd hb hph
  obtain ⟨hall, -⟩ := hfast hF
  have hsm : Same a.cmd a.deps r.cmd r.initDep := ⟨h1.symm, fun x => (h2 x).symm⟩
  refine ⟨Final.of_same ⟨fun l k d hl hd hk _ => ?_, fun l f hl hf hfa => ?_⟩ hsm.symm,
    Or.inl ((root_fast g H dst hdst id a ha hF).of_same hsm)⟩
  · have := hall l k d hl hd hk
    exact ⟨this.1, this.2⟩
  · have := hnofast l f hl hf
    rw [hfa] at this; cases this

/-! ### The keys of the steps

Each is about one world, before a step of a replica `dst`, in the terms the step's obligation
leaves to the solvers. -/

/-- Line 86 at `dst`, for a command it pre-accepted before: what `validated_preok` needs of a
new `ValidateOK` of `i`, validated with the payload `c` and the dependencies `D`. -/
theorem vkey_preok (g : GW) (H : Inv g) (dst : MachineRef) (hdst : is_Replica dst g) (i : tId)
    (c : Int) (D : PSet tId)
    (hcD : ∀ (li : MachineRef) (fi : tPa), is_Replica li g →
      (g.machines li).fields.Replica_pa.get i = some fi → c = fi.cmd ∧ D.Equiv fi.deps) :
    ∀ (p : Msg E), is_ePreAcceptOK p → sent p g → (ePreAcceptOK_payload_of p).sender = dst →
      ∀ (li lj : MachineRef) (fi fj : tPa), is_Replica li g → is_Replica lj g →
      (g.machines li).fields.Replica_pa.get i = some fi →
      (g.machines lj).fields.Replica_pa.get (ePreAcceptOK_payload_of p).cid = some fj →
      (ePreAcceptOK_payload_of p).cid ≠ i → conflicts fi.cmd fj.cmd = true →
      ¬ i ∈ (ePreAcceptOK_payload_of p).deps → ¬ (ePreAcceptOK_payload_of p).cid ∈ fi.deps →
      invHas (invalidators (g.machines dst).fields.Replica_st i c D)
        (ePreAcceptOK_payload_of p).cid = false →
      JDec g (ePreAcceptOK_payload_of p).cid i := by
  intro p hp hs hsnd li lj fi fj hli hlj hfi hfj hne hconf hni hnj hnin
  rw [invHas_false] at hnin
  obtain ⟨hc, hD⟩ := hcD li fi hli hfi
  obtain ⟨r, hr⟩ := get_of_mem (voters.preok_known H.hvo p hp ⟨dst⟩ hdst hs hsnd)
  obtain ⟨-, hinit⟩ := voters.preok_recorded H.hvo p hp ⟨dst⟩ hdst r hs hsnd hr
  exact line86 g H dst hdst i c D li fi hli hfi hc hD _ lj fj hlj hfj hne r hr hinit hconf
    (fun h => hni (ordering.preok_init H.hord p hp ⟨lj⟩ hlj fj i hs hfj h)) hnj hnin

/-- Line 86 at `dst`, for a command it validated before: what `validated_pair` needs. -/
theorem vkey_pair (g : GW) (H : Inv g) (hvv : vval g) (dst : MachineRef) (hdst : is_Replica dst g)
    (i : tId) (c : Int) (D : PSet tId)
    (hcD : ∀ (li : MachineRef) (fi : tPa), is_Replica li g →
      (g.machines li).fields.Replica_pa.get i = some fi → c = fi.cmd ∧ D.Equiv fi.deps) :
    ∀ (w : Msg E), is_eValidateOK w → sent w g → (eValidateOK_payload_of w).sender = dst →
      ∀ (li lj : MachineRef) (fi fj : tPa), is_Replica li g → is_Replica lj g →
      (g.machines li).fields.Replica_pa.get i = some fi →
      (g.machines lj).fields.Replica_pa.get (eValidateOK_payload_of w).cid = some fj →
      (eValidateOK_payload_of w).cid ≠ i →
      (conflicts fi.cmd fj.cmd = true ∨ conflicts fj.cmd fi.cmd = true) →
      ¬ (eValidateOK_payload_of w).cid ∈ fi.deps → ¬ i ∈ fj.deps →
      invHas (invalidators (g.machines dst).fields.Replica_st i c D)
        (eValidateOK_payload_of w).cid = false →
      JDec g (eValidateOK_payload_of w).cid i := by
  intro w hw hs hsnd li lj fi fj hli hlj hfi hfj hne hconf hnj hni hnin
  rw [invHas_false] at hnin
  obtain ⟨hc, hD⟩ := hcD li fi hli hfi
  have hconf' : conflicts fi.cmd fj.cmd = true := by
    rcases hconf with h | h
    · exact h
    · exact (conflict_facts.conflicts_symm H.hcf _ _).trans h
  obtain ⟨r, hr⟩ := get_of_mem (vval.validated_known hvv w hw ⟨dst⟩ hdst hs hsnd)
  obtain ⟨hinit, -, -⟩ := vval.validated_rec hvv w hw ⟨dst⟩ hdst r hs hsnd hr
  exact line86 g H dst hdst i c D li fi hli hfi hc hD _ lj fj hlj hfj hne r hr hinit hconf' hni
    hnj hnin

/-- What `validated_preok` needs of a new `PreAcceptOK` of `j` from `dst`, with the payload
`c`: it depends on every command `dst` validated before whose initial payload conflicts. -/
theorem vkey_validated (g : GW) (H : Inv g) (hvv : vval g) (dst : MachineRef)
    (hdst : is_Replica dst g) (c : Int) (hc0 : c ≠ 0) :
    ∀ (v : Msg E), is_eValidateOK v → sent v g → (eValidateOK_payload_of v).sender = dst →
      ∀ (li : MachineRef) (fi : tPa), is_Replica li g →
      (g.machines li).fields.Replica_pa.get (eValidateOK_payload_of v).cid = some fi →
      conflicts fi.cmd c = true →
      (eValidateOK_payload_of v).cid ∈ conflictIds (g.machines dst).fields.Replica_st c := by
  intro v hv hs hsnd li fi hli hfi hconf
  obtain ⟨r, hr⟩ := get_of_mem (vval.validated_known hvv v hv ⟨dst⟩ hdst hs hsnd)
  obtain ⟨-, hcmd, -⟩ := vval.validated_rec hvv v hv ⟨dst⟩ hdst r hs hsnd hr
  exact known_validated g H dst hdst _ r hr hcmd li fi hli hfi c hc0 hconf

/-- Line 73: the commands of the entries were decided with `Nop` or with dependencies that
have the recovered command. -/
theorem vkey_clear (g : GW) (H : Inv g) (dst : MachineRef) (hdst : is_Replica dst g) :
    ∀ (k : tKey) (a : tRc), (g.machines dst).fields.Replica_rc.get k = some a →
      allClear (g.machines dst).fields.Replica_st a.inv k.cid = true →
      ∀ y, y ∈ a.inv → y.cid ≠ k.cid ∧
        ∀ (lj : MachineRef) (fj : tPa), is_Replica lj g →
          (g.machines lj).fields.Replica_pa.get y.cid = some fj → ¬ k.cid ∈ fj.deps →
          JDec g y.cid k.cid := by
  intro k a ha hcl y hy
  obtain ⟨ev, hev, hsv, hcid, -, hin⟩ := witnesses.inv_from H.hw ⟨dst⟩ hdst k a y ha hy
  have hne := entries.entry_ne H.hen ev hev y hsv hin
  rw [hcid] at hne
  refine ⟨hne, fun lj fj hlj hfj hni => ?_⟩
  obtain ⟨r, hr, hc, hP⟩ := allClear_spec _ a.inv k.cid hcl y hy
  refine jdec_of_committed g H dst hdst y.cid k.cid r hr hc hP fun lj' fj' hlj' hfj' => ?_
  have ho1 := owners.pa_owner H.ho ⟨lj'⟩ hlj' y.cid (mem_of_get hfj')
  have ho2 := owners.pa_owner H.ho ⟨lj⟩ hlj y.cid (mem_of_get hfj)
  have : lj' = lj := ho1.trans ho2.symm
  subst this
  rw [hfj] at hfj'
  cases hfj'
  exact hni

/-- The command of an entry a recovery kept has a record at its initial coordinator. -/
theorem entry_known (g : GW) (H : Inv g) (l : MachineRef) (hl : is_Replica l g) (k : tKey)
    (a : tRc) (ha : (g.machines l).fields.Replica_rc.get k = some a) (y : tInv) (hy : y ∈ a.inv)
    (lx : MachineRef) (hlx : is_Replica lx g) (hrep : lx = y.cid.rep) :
    y.cid ∈ (g.machines lx).fields.Replica_pa := by
  obtain ⟨ev, hev, hsv, -, -, hin⟩ := witnesses.inv_from H.hw ⟨l⟩ hl k a y ha hy
  cases hcom : y.com with
  | false => exact entries.entry_sub H.hen ev hev y ⟨lx⟩ hlx hsv hin hcom hrep
  | true =>
    obtain ⟨lv, hlvd⟩ : ∃ lv, lv = leader y.cid y.bal := ⟨_, rfl⟩
    have hlv : is_Replica lv g := (config.replicas_kind H.hc _).mp
      (hlvd ▸ com_entries.entry_com_leader H.hce ev hev y hsv hin hcom)
    cases hgd : (g.machines lv).fields.Replica_ac.get { cid := y.cid, bal := y.bal } with
    | some d =>
      have h1 := (com_entries.entry_com_slow H.hce ev hev y ⟨lv⟩ hlv d hsv hin hcom hgd).2
      exact values.ac_csub H.hval ⟨lv⟩ hlv ⟨lx⟩ hlx _ d hgd h1 hrep
    | none =>
      obtain ⟨h0, hmem⟩ := com_entries.entry_com_fast_known H.hce ev hev y ⟨lv⟩ hlv hsv hin hcom
        hlvd (not_mem_of_get_none hgd)
      have : lv = lx := by rw [hlvd, h0, leaders.leader_zero H.hld, hrep]
      rw [← this]
      exact hmem

/-- The steps that commit `i` with a value `(c, D)`: Visibility against every committed record,
in either order. -/
abbrev VisAgainst (g : GW) (i : tId) (c : Int) (D : PSet tId) : Prop :=
  ∀ (q : MachineRef) (j : tId) (r2 : tRec), is_Replica q g →
    (g.machines q).fields.Replica_st.get j = some r2 → j ≠ i →
    r2.phase = tPhase.Committed → r2.cmd ≠ 1 → c ≠ 1 →
    (conflicts c r2.cmd = true ∨ conflicts r2.cmd c = true) → i ∈ r2.dep ∨ j ∈ D

theorem vkey_commit (g : GW) (H : Inv g) (hS : safety g) (V : VInv g) (i : Nat)
    (src dst : MachineRef) (pl : tCommit)
    (hlog : g.log i = some { src := src, dst := dst, ev := E.eCommit pl }) :
    VisAgainst g pl.cid pl.cmd pl.deps := by
  intro q j r2 hq hr2 hne hc2 hn2 hn1 hconf
  obtain ⟨hf, hr⟩ := value_commit g H hS ⟨i, src, dst, E.eCommit pl⟩ ⟨pl, rfl⟩ hlog
  exact vis_new g H hS V _ _ _ (hr hn1) hf q j r2 hq hr2 hne hc2 hn2 hn1 hconf

theorem vkey_fast (g : GW) (H : Inv g) (hS : safety g) (V : VInv g) (dst : MachineRef)
    (hdst : is_Replica dst g) :
    ∀ (id : tId) (a : tPa) (r : tRec), (g.machines dst).fields.Replica_pa.get id = some a →
      (g.machines dst).fields.Replica_st.get id = some r → a.done = false → r.bal = 0 →
      r.phase = tPhase.PreAccepted → fsize ≤ (a.eqs.card : Int) →
      VisAgainst g id r.cmd r.initDep := by
  intro id a r ha hr hnd hb hph hF q j r2 hq hr2 hne hc2 hn2 hn1 hconf
  obtain ⟨hf, hroot⟩ := value_fast g H hS dst hdst id a r ha hr hnd hb hph hF
  exact vis_new g H hS V _ _ _ hroot hf q j r2 hq hr2 hne hc2 hn2 hn1 hconf

theorem vkey_accept (g : GW) (H : Inv g) (hS : safety g) (V : VInv g) (dst : MachineRef)
    (hdst : is_Replica dst g) :
    ∀ (id : tId) (r : tRec) (a1 : tAc), (g.machines dst).fields.Replica_st.get id = some r →
      (g.machines dst).fields.Replica_ac.get { cid := id, bal := r.bal } = some a1 →
      r.phase = tPhase.Accepted → a1.done = false → qsize ≤ (a1.acks.card : Int) →
      VisAgainst g id r.cmd r.dep := by
  intro id r a1 hr ha1 hph hnd hq q j r2 hq2 hr2 hne hc2 hn2 hn1 hconf
  obtain ⟨hf, hroot⟩ := value_accept g H hS dst hdst id r a1 hr ha1 hph hnd hq
  exact vis_new g H hS V _ _ _ (hroot hn1) hf q j r2 hq2 hr2 hne hc2 hn2 hn1 hconf

/-- Line 54: the committed answer the recovery keeps. -/
theorem vkey_recover (g : GW) (H : Inv g) (hS : safety g) (V : VInv g) (dst : MachineRef)
    (hdst : is_Replica dst g) :
    ∀ (k : tKey) (a : tRc), (g.machines dst).fields.Replica_rc.get k = some a → a.com = true →
      VisAgainst g k.cid a.vcmd a.vdeps := by
  intro k a ha hcom q j r2 hq hr2 hne hc2 hn2 hn1 hconf
  have hvm := recovery.rc_vfrom H.hrcv ⟨dst⟩ hdst k a ha (Or.inl hcom)
  obtain ⟨e3, he3, hs3, hsnd3, hin3, hb3⟩ := witnesses.rc_replied H.hw ⟨dst⟩ hdst k a a.vfrom ha hvm
  obtain ⟨-, hc3, hcom3, -⟩ := recovery.rc_v H.hrcv ⟨dst⟩ hdst k a e3 he3 ha (Or.inl hcom) hs3 hsnd3 hin3 hb3
  have hd3 := recovery.rc_v_deps H.hrcv ⟨dst⟩ hdst k a e3 he3 ha (Or.inl hcom) hs3 hsnd3 hin3 hb3
  obtain ⟨hf, hroot⟩ := value_reply g H hS e3 he3 hs3 (hcom3 hcom)
  have hsm : Same (eRecoverOK_payload_of e3).cmd (eRecoverOK_payload_of e3).dep a.vcmd a.vdeps :=
    ⟨hc3, hd3⟩
  rw [hin3] at hf hroot
  exact vis_new g H hS V _ _ _ ((hroot (by rw [hc3]; exact hn1)).of_same hsm) (hf.of_same hsm.symm)
    q j r2 hq hr2 hne hc2 hn2 hn1 hconf

/-- Line 77: the late committed answer. -/
theorem vkey_late (g : GW) (H : Inv g) (hS : safety g) (V : VInv g) (dst : MachineRef)
    (hdst : is_Replica dst g) :
    ∀ (k : tKey) (a : tRc), (g.machines dst).fields.Replica_rc.get k = some a → a.late = true →
      a.lphase = tPhase.Committed → VisAgainst g k.cid a.lcmd a.ldeps := by
  intro k a ha hl hlp q j r2 hq hr2 hne hc2 hn2 hn1 hconf
  obtain ⟨e, he, hs, hsnd, hcid, hbal⟩ := witnesses.rc_lfrom H.hw ⟨dst⟩ hdst k a ha hl
  obtain ⟨hp, hc3⟩ := recovery.rc_l H.hrcv ⟨dst⟩ hdst k a e he ha hl hs hsnd hcid hbal
  have hd3 := recovery.rc_l_deps H.hrcv ⟨dst⟩ hdst k a e he ha hl hs hsnd hcid hbal
  obtain ⟨hf, hroot⟩ := value_reply g H hS e he hs (hp.trans hlp)
  have hsm : Same (eRecoverOK_payload_of e).cmd (eRecoverOK_payload_of e).dep a.lcmd a.ldeps :=
    ⟨hc3, hd3⟩
  rw [hcid] at hf hroot
  exact vis_new g H hS V _ _ _ ((hroot (by rw [hc3]; exact hn1)).of_same hsm) (hf.of_same hsm.symm)
    q j r2 hq hr2 hne hc2 hn2 hn1 hconf

/-! ## The obligations of the new lemmas

As for the other lemmas (`lemma_step` in `Examples/EPaxos/Basics.lean`), each is stated by hand
with the premises of its lemma, and keeps what it needs. -/

set_option hygiene false in
/-- `Inv g`, from the premises of an obligation of `vdecided`, `vorder` or `visible`. -/
scoped macro "theInv" : term =>
  `(({ hc := h_config, hsd := h_senders, hsz := h_sizes, hld := h_leaders,
       hcf := h_conflict_facts, ho := h_owners, hstg := h_stages, hrec := h_records,
       hini := h_inits, hprr := h_prereplies, hcnd := h_candidates, hval := h_values,
       hvo := h_voters, hord := h_ordering, hph := h_phase1, hvt := h_votes, hpm := h_promises,
       hrcv := h_recovery, hdec := h_decisions, hcd := h_committed, hrp := h_reported,
       hev := h_evidence, hout := h_outcomes, hvd := h_validated, hbl := h_belated,
       hivd := h_invalidated, hwt := h_waiting, hen := h_entries, hce := h_com_entries,
       hfp := h_fastpath, hw := h_witnesses, hacc := h_accepted } : Inv g))

scoped macro "vacc_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step vacc using config senders leaders owners votes
      proves acceptok_leader acceptok_proposed at $ev => $tac)

scoped macro "vacc_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry vacc using config senders leaders owners votes
      proves acceptok_leader acceptok_proposed at $mach => $tac)

scoped macro "vval_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step vval using owners records
      proves validate_ballot validated_known validated_rec at $ev => $tac)

scoped macro "vval_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry vval using owners records
      proves validate_ballot validated_known validated_rec at $mach => $tac)

scoped macro "vrc_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step vrc using recovery proves rc_vacks rc_vquorum out_64_none at $ev => $tac)

scoped macro "vrc_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry vrc using recovery proves rc_vacks rc_vquorum out_64_none at $mach => $tac)

scoped macro "vwitness_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step vwitness using proves vacks_replied at $ev => $tac)

scoped macro "vwitness_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry vwitness using proves vacks_replied at $mach => $tac)

scoped macro "vdecided_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step vdecided using config senders sizes leaders conflict_facts owners stages records
        inits prereplies candidates values voters ordering phase1 votes promises recovery
        decisions committed reported evidence outcomes validated belated invalidated waiting
        entries com_entries fastpath witnesses accepted vacc
      proves out_73_decided at $ev => $tac)

scoped macro "vdecided_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry vdecided using config senders sizes leaders conflict_facts owners stages records
        inits prereplies candidates values voters ordering phase1 votes promises recovery
        decisions committed reported evidence outcomes validated belated invalidated waiting
        entries com_entries fastpath witnesses accepted vacc
      proves out_73_decided at $mach => $tac)

scoped macro "vorder_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step vorder using config senders sizes leaders conflict_facts owners stages records
        inits prereplies candidates values voters ordering phase1 votes promises recovery
        decisions committed reported evidence outcomes validated belated invalidated waiting
        entries com_entries fastpath witnesses accepted vacc vval preaccepts validations
      proves validated_preok validated_pair at $ev => $tac)

scoped macro "vorder_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry vorder using config senders sizes leaders conflict_facts owners stages records
        inits prereplies candidates values voters ordering phase1 votes promises recovery
        decisions committed reported evidence outcomes validated belated invalidated waiting
        entries com_entries fastpath witnesses accepted vacc vval preaccepts validations
      proves validated_preok validated_pair at $mach => $tac)

scoped macro "visible_step " ev:ident " => " tac:tacticSeq : command =>
  `(lemma_step visible using config senders sizes leaders conflict_facts owners stages records
        inits prereplies candidates values voters ordering phase1 votes promises recovery
        decisions committed reported evidence outcomes validated belated invalidated waiting
        entries com_entries fastpath witnesses accepted safety vacc vval vrc vwitness vdecided
        vorder
      proves visibility at $ev => $tac)

scoped macro "visible_entry " mach:ident " => " tac:tacticSeq : command =>
  `(lemma_entry visible using config senders sizes leaders conflict_facts owners stages records
        inits prereplies candidates values voters ordering phase1 votes promises recovery
        decisions committed reported evidence outcomes validated belated invalidated waiting
        entries com_entries fastpath witnesses accepted safety vacc vval vrc vwitness vdecided
        vorder
      proves visibility at $mach => $tac)

end EPaxos
