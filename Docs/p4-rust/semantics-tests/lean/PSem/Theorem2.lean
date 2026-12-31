/- Theorem 2: a handler may be treated as one step. -/
import PSem.Theorem3
open Classical Reduction
namespace P

/-- the program without its specs, and without anything else that makes an order visible -/
def Prog.noSpecs (P : Prog) : Prog :=
  { P with spec := fun s => { P.spec s with obs := fun _ => false }, extraVis := fun _ => false,
           newVis := fun _ => false }

variable {P : Prog}

theorem no_observed {k ev} : ¬ Observed P.noSpecs k ev := by rintro ⟨s, h, _⟩; cases h
theorem specRun_noSpecs {k ev v} : specRun P.noSpecs k ev v = id := specRun_id no_observed

/-- status `run` or `put` -/
def Busy (c : Cfg) (a : Addr) : Prop := ∃ r, c.M a = some r ∧ ((∃ κ d, r.st = .run κ d) ∨ ∃ m t κ, r.st = .put m t κ)

/-- The steps of `P`, where a part runs until the machine is not busy: from one input to the next,
without a stop in between.  (A crash inside the segment also ends the part.) -/
noncomputable def sysAtomic (P : Prog) : Reduction.Sys Cfg (Option Addr) :=
  ⟨Step P, Err P, fun a c => if ∃ x, a = some x ∧ Busy c x then .post else .stop⟩

theorem atomic_stop {a c} : (sysAtomic P).phase a c = .stop ↔ ∀ x, a = some x → ¬ Busy c x := by
  simp only [sysAtomic]
  split
  · next h => obtain ⟨x, h1, h2⟩ := h; simp only [reduceCtorEq, false_iff]; exact fun h => h x h1 h2
  · next h => simp only [true_iff]; exact fun x h1 h2 => h ⟨x, h1, h2⟩

theorem quiet_iff {c : Cfg} : Quiet c ↔ ∀ a, ¬ Busy c a := by
  constructor
  · rintro h a ⟨r, hr, ⟨κ, d, h1⟩ | ⟨m, t, κ, h1⟩⟩
    · exact (h a r hr).1 κ d h1
    · exact (h a r hr).2 m t κ h1
  · intro h a r hr
    exact ⟨fun κ d h1 => h a ⟨r, hr, .inl ⟨κ, d, h1⟩⟩, fun m t κ h1 => h a ⟨r, hr, .inr ⟨m, t, κ, h1⟩⟩⟩

/-- No machine reaches an `assume` after a visible operation of the same segment, and the code of
machines does not read the specs. -/
def NoLateAssume (P : Prog) (c0 : Cfg) : Prop :=
  ∀ c, (sys P).Reach c0 c → ∀ a r s κ d, c.M a = some r → r.st = .run (s :: κ) d →
    ((∃ e, s = .assume e) → d ≠ .done) ∧ (∀ e, s ≠ .assertS e) ∧ (∀ e, s ≠ .assumeS e)

/-- without `queue` and idle code, no machine is ever at `put` -/
theorem no_put {c0 c : Cfg} (hs : ∀ k, ¬ split P k) (h0 : Quiet c0) (h : (sys P).Reach c0 c) :
    ∀ a r m t κ, c.M a = some r → r.st ≠ .put m t κ := by
  obtain ⟨n, h⟩ := h
  induction n generalizing c with
  | zero => cases h; intro a r m t κ hr; exact (h0 a r hr).2 m t κ
  | succ n ih =>
    obtain ⟨d, b, r', _, s⟩ := h.unsnoc
    have ih := ih r'
    intro a r m t κ hr hst
    cases s with
    | @net _ t' r0 f b' hr0 hb hf =>
      obtain ⟨r1, h1, h2 | h2 | h2⟩ := app_at hr
      · obtain ⟨rfl, rfl⟩ := h2; rw [h1, pushO_st] at hst; exact ih _ _ m t κ hr0 hst
      · cases h2.2
      · rw [h1, pushO_st] at hst; exact ih _ _ m t κ h2.2.2 hst
    | @mach _ p r0 e r2 hr0 hm hf =>
      obtain ⟨r1, h1, h2 | h2 | h2⟩ := app_at hr
      · obtain ⟨rfl, rfl⟩ := h2; rw [h1, pushO_st] at hst
        cases hm with
        | take hg _ => cases hg <;> simp_all
        | idle hg _ => cases hg <;> simp_all
        | free hg => cases hg <;> simp_all
        | act hg =>
          cases hg
          case loc hl =>
            cases hl
            case enterNow => simp only at hst; split at hst <;> cases hst
            all_goals simp at hst
          case sendSplit => exact hs _ (by assumption)
          all_goals simp at hst
      · obtain ⟨_, _, k, v, h3, _⟩ := (mstep_has hm).2.2.1 _ _ h2.2
        rw [h1, pushO_st, h3] at hst
        rcases mkNew_st (P := P) (k := k) (v := v) with h | h <;> rw [h] at hst <;> cases hst
      · rw [h1, pushO_st] at hst; exact ih _ _ m t κ h2.2.2 hst

/-- then the stops of C1 are exactly the ends of segments -/
theorem stop_iff {c0 c : Cfg} (hs : ∀ k, ¬ split P k) (h0 : Quiet c0) (hn : NoLateAssume P.noSpecs c0)
    (h : (sys P.noSpecs).Reach c0 c) (a) :
    (sys P.noSpecs).phase a c = .stop ↔ (sysAtomic P.noSpecs).phase a c = .stop := by
  rw [atomic_stop]
  constructor
  · rintro hp x rfl ⟨r, hr, h1⟩
    have hp : phase P.noSpecs (some x) c = .stop := hp
    rw [phase_some hr] at hp
    rcases h1 with ⟨κ, d, h1⟩ | ⟨m, t, κ, h1⟩
    · cases κ with
      | nil => unfold phaseR at hp; simp only [h1] at hp; cases d <;> cases hp
      | cons s κ =>
        obtain ⟨h2, h3, h4⟩ := hn c h x r s κ d hr h1
        unfold phaseR at hp; simp only [h1] at hp
        split at hp
        · next h5 =>
          rcases h5 with ⟨h5, _⟩ | ⟨h5, h6⟩
          · cases s
            case send => rcases h5 with h | h | ⟨_, _, k, _, _, h⟩
                         · exact no_observed h
                         · cases h
                         · exact hs k h
            case announce => rcases h5 with h | h
                             · exact no_observed h
                             · cases h
            case new => cases h5
            case assertS => exact h3 _ rfl
            case assumeS => exact h4 _ rfl
            all_goals exact h5
          · exact h2 h5 h6
        · cases d <;> cases hp
    · exact no_put (P := P.noSpecs) hs h0 h x r m t κ hr h1
  · intro hq
    cases a with
    | none => rfl
    | some x =>
      show phase P.noSpecs (some x) c = .stop
      cases hr : c.M x with
      | none => simp only [phase, hr]
      | some r =>
        rw [phase_some hr]
        have : ∀ κ d, r.st ≠ .run κ d := fun κ d h => hq x rfl ⟨r, hr, .inl ⟨κ, d, h⟩⟩
        unfold phaseR; split
        · next h => exact absurd h (this _ _)
        · next h => exact absurd h (this _ _)
        · rfl

theorem solo_atomic {c0 : Cfg} (hs : ∀ k, ¬ split P k) (h0 : Quiet c0) (hn : NoLateAssume P.noSpecs c0)
    {a k} {c d : Cfg} (h : (sys P.noSpecs).Solo a k c d) :
    (sys P.noSpecs).Reach c0 c → (sysAtomic P.noSpecs).Solo a k c d := by
  induction h with
  | nil => intro _; exact .nil _
  | cons s hk _ ih =>
    rintro ⟨n, r⟩
    have h1 : (sys P.noSpecs).Reach c0 _ := ⟨n+1, r.snoc trivial s⟩
    exact .cons s (hk.imp id (fun h h' => h ((stop_iff hs h0 hn h1 _).2 h'))) (ih h1)

theorem solo_atomic' {c0 : Cfg} (hs : ∀ k, ¬ split P k) (h0 : Quiet c0) (hn : NoLateAssume P.noSpecs c0)
    {a k} {c d : Cfg} (h : (sysAtomic P.noSpecs).Solo a k c d) :
    (sys P.noSpecs).Reach c0 c → (sys P.noSpecs).Solo a k c d := by
  induction h with
  | nil => intro _; exact .nil _
  | cons s hk _ ih =>
    rintro ⟨n, r⟩
    have h1 : (sys P.noSpecs).Reach c0 _ := ⟨n+1, r.snoc trivial s⟩
    exact .cons s (hk.imp id (fun h h' => h ((stop_iff hs h0 hn h1 _).1 h'))) (ih h1)

theorem bigs_atomic {c0 : Cfg} (hs : ∀ k, ¬ split P k) (h0 : Quiet c0) (hn : NoLateAssume P.noSpecs c0)
    {c d : Cfg} : (sys P.noSpecs).Reach c0 c →
    ((sys P.noSpecs).Bigs c d ↔ (sysAtomic P.noSpecs).Bigs c d) := by
  intro hr
  constructor
  · intro h
    induction h with
    | nil => exact .nil _
    | cons b _ ih =>
      obtain ⟨a, k, so, hst⟩ := b
      obtain ⟨n, r⟩ := hr
      have h1 := Reducible.run_append r (Reducible.solo_run so)
      exact .cons ⟨a, k, solo_atomic hs h0 hn so ⟨n, r⟩, (stop_iff hs h0 hn h1 _).1 hst⟩ (ih h1)
  · intro h
    induction h with
    | nil => exact .nil _
    | cons b _ ih =>
      obtain ⟨a, k, so, hst⟩ := b
      have so' := solo_atomic' hs h0 hn so hr
      obtain ⟨n, r⟩ := hr
      have h1 := Reducible.run_append r (Reducible.solo_run so')
      exact .cons ⟨a, k, so', (stop_iff hs h0 hn h1 _).2 hst⟩ (ih h1)

/-! ### leaving out the specs -/

theorem loc_ns {a r r2} : Loc P a r r2 ↔ Loc P.noSpecs a r r2 := by
  constructor <;> intro h <;> cases h
  case mp.assign h1 h2 => exact .assign h1 h2
  case mp.choose h1 h2 h3 => exact .choose h1 h2 h3
  case mp.assert h1 h2 => exact .assert h1 h2
  case mp.assume h1 h2 => exact .assume h1 h2
  case mp.ite h1 h2 => exact .ite h1 h2
  case mp.whileT h1 h2 => exact .whileT h1 h2
  case mp.whileF h1 h2 => exact .whileF h1 h2
  case mp.receive h1 => exact .receive h1
  case mp.goto h1 => exact .goto (P := P.noSpecs) h1
  case mp.enterNow h1 h2 h3 => exact .enterNow (P := P.noSpecs) h1 h2 h3
  case mp.enterIn h1 h2 h3 h4 => exact .enterIn (P := P.noSpecs) h1 h2 h3 h4
  case mp.raiseOn h1 h2 h3 => exact .raiseOn (P := P.noSpecs) h1 h2 h3
  case mp.raiseIgnore h1 h2 h3 h4 => exact .raiseIgnore (P := P.noSpecs) h1 h2 h3 h4
  case mp.raiseHalt h1 h2 h3 h4 h5 h6 => exact .raiseHalt (P := P.noSpecs) h1 h2 h3 h4 h5 h6
  case mp.halt h1 => exact .halt (P := P.noSpecs) h1
  case mp.haltNow h1 => exact .haltNow h1
  case mp.fin h1 => exact .fin h1
  case mp.endSeg h1 => exact .endSeg (P := P.noSpecs) h1
  case mpr.assign h1 h2 => exact .assign h1 h2
  case mpr.choose h1 h2 h3 => exact .choose h1 h2 h3
  case mpr.assert h1 h2 => exact .assert h1 h2
  case mpr.assume h1 h2 => exact .assume h1 h2
  case mpr.ite h1 h2 => exact .ite h1 h2
  case mpr.whileT h1 h2 => exact .whileT h1 h2
  case mpr.whileF h1 h2 => exact .whileF h1 h2
  case mpr.receive h1 => exact .receive h1
  case mpr.goto h1 => exact .goto (P := P) h1
  case mpr.enterNow h1 h2 h3 => exact .enterNow (P := P) h1 h2 h3
  case mpr.enterIn h1 h2 h3 h4 => exact .enterIn (P := P) h1 h2 h3 h4
  case mpr.raiseOn h1 h2 h3 => exact .raiseOn (P := P) h1 h2 h3
  case mpr.raiseIgnore h1 h2 h3 h4 => exact .raiseIgnore (P := P) h1 h2 h3 h4
  case mpr.raiseHalt h1 h2 h3 h4 h5 h6 => exact .raiseHalt (P := P) h1 h2 h3 h4 h5 h6
  case mpr.halt h1 => exact .halt (P := P) h1
  case mpr.haltNow h1 => exact .haltNow h1
  case mpr.fin h1 => exact .fin h1
  case mpr.endSeg h1 => exact .endSeg (P := P) h1

theorem go_ns {a r k r2} : Go P a r k r2 ↔ Go P.noSpecs a r k r2 := by
  constructor <;> intro h <;> cases h
  case mp.entry h1 h2 => exact .entry (P := P.noSpecs) h1 h2
  case mp.takeOn h1 h2 => exact .takeOn (P := P.noSpecs) h1 h2
  case mp.takeIgnore h1 h2 h3 => exact .takeIgnore (P := P.noSpecs) h1 h2 h3
  case mp.takeHalt h1 h2 h3 h4 => exact .takeHalt (P := P.noSpecs) h1 h2 h3 h4
  case mp.resume h1 h2 => exact .resume h1 h2
  case mp.resumeHalt h1 h2 h3 => exact .resumeHalt h1 h2 h3
  case mp.idleReady h1 h2 => exact .idleReady (P := P.noSpecs) h1 h2
  case mp.idleWait h1 => exact .idleWait h1
  case mp.act h1 h2 h3 => exact .act (P := P.noSpecs) h1 h2 h3
  case mp.restartEntry h1 h2 h3 => exact .restartEntry (P := P.noSpecs) h1 h2 h3
  case mp.restart h1 h2 h3 => exact .restart (P := P.noSpecs) h1 h2 h3
  case mpr.entry h1 h2 => exact .entry (P := P) h1 h2
  case mpr.takeOn h1 h2 => exact .takeOn (P := P) h1 h2
  case mpr.takeIgnore h1 h2 h3 => exact .takeIgnore (P := P) h1 h2 h3
  case mpr.takeHalt h1 h2 h3 h4 => exact .takeHalt (P := P) h1 h2 h3 h4
  case mpr.resume h1 h2 => exact .resume h1 h2
  case mpr.resumeHalt h1 h2 h3 => exact .resumeHalt h1 h2 h3
  case mpr.idleReady h1 h2 => exact .idleReady (P := P) h1 h2
  case mpr.idleWait h1 => exact .idleWait h1
  case mpr.act h1 h2 h3 => exact .act (P := P) h1 h2 h3
  case mpr.restartEntry h1 h2 h3 => exact .restartEntry (P := P) h1 h2 h3
  case mpr.restart h1 h2 h3 => exact .restart (P := P) h1 h2 h3

/-- the effects are the same, except on the specs -/
def SameEff (e e' : Eff) : Prop := e'.del = e.del ∧ e'.hist = e.hist ∧ e'.new = e.new ∧ e'.flt = e.flt

theorem act_to_ns {kd S S' a r e r2} (h : Act P kd S a r e r2)
    (hn : ∀ s κ d, r.st = .run (s :: κ) d → (∀ e, s ≠ .assertS e) ∧ (∀ e, s ≠ .assumeS e)) :
    ∃ e', SameEff e e' ∧ Act P.noSpecs kd S' a r e' r2 := by
  cases h
  case loc h => exact ⟨_, ⟨rfl, rfl, rfl, rfl⟩, .loc (loc_ns.1 h)⟩
  case assertS h1 h2 => exact absurd rfl ((hn _ _ _ h1).1 _)
  case assumeS h1 h2 => exact absurd rfl ((hn _ _ _ h1).2 _)
  case send h1 h2 h3 h4 h5 h6 h7 h8 h9 h10 =>
    exact ⟨_, by exact ⟨rfl, rfl, rfl, rfl⟩, .send (P := P.noSpecs) h1 h2 h3 h4 h5 h6 h7 h8 (not_fail no_observed) h10⟩
  case sendSplit h1 h2 h3 h4 h5 h6 h7 h8 h9 h10 =>
    exact ⟨_, by exact ⟨rfl, rfl, rfl, rfl⟩, .sendSplit (P := P.noSpecs) h1 h2 h3 h4 h5 h6 h7 h8 (not_fail no_observed) h10⟩
  case put h1 => exact ⟨_, ⟨rfl, rfl, rfl, rfl⟩, .put h1⟩
  case announce h1 h2 h3 h4 h5 =>
    exact ⟨_, by exact ⟨rfl, rfl, rfl, rfl⟩, .announce (P := P.noSpecs) h1 h2 h3 h4 (not_fail no_observed)⟩
  case new h1 h2 h3 => exact ⟨_, ⟨rfl, rfl, rfl, rfl⟩, .new (P := P.noSpecs) h1 h2 h3⟩
  case crash h1 h2 => exact ⟨_, ⟨rfl, rfl, rfl, rfl⟩, .crash (P := P.noSpecs) h1 h2⟩

theorem act_of_ns {kd S S' a r e r2} (h : Act P.noSpecs kd S a r e r2)
    (hn : ∀ s κ d, r.st = .run (s :: κ) d → (∀ e, s ≠ .assertS e) ∧ (∀ e, s ≠ .assumeS e)) :
    (∃ e', SameEff e e' ∧ Act P kd S' a r e' r2) ∨ CodeErr P kd S' a r := by
  cases h
  case loc h => exact .inl ⟨_, ⟨rfl, rfl, rfl, rfl⟩, .loc (loc_ns.2 h)⟩
  case assertS h1 h2 => exact absurd rfl ((hn _ _ _ h1).1 _)
  case assumeS h1 h2 => exact absurd rfl ((hn _ _ _ h1).2 _)
  case send ev _ _ _ _ _ v k h1 h2 h3 h4 h5 h6 h7 h8 h9 h10 =>
    by_cases hf : SpecFail P S' r.kind ev v
    · exact .inr (.send h1 h2 h3 h4 (.inr (.inr (.inr (.inr hf)))))
    · exact .inl ⟨_, by exact ⟨rfl, rfl, rfl, rfl⟩, .send (P := P) h1 h2 h3 h4 h5 h6 h7 h8 hf h10⟩
  case sendSplit ev _ _ _ _ _ v k h1 h2 h3 h4 h5 h6 h7 h8 h9 h10 =>
    by_cases hf : SpecFail P S' r.kind ev v
    · exact .inr (.send h1 h2 h3 h4 (.inr (.inr (.inr (.inr hf)))))
    · exact .inl ⟨_, by exact ⟨rfl, rfl, rfl, rfl⟩, .sendSplit (P := P) h1 h2 h3 h4 h5 h6 h7 h8 hf h10⟩
  case put h1 => exact .inl ⟨_, ⟨rfl, rfl, rfl, rfl⟩, .put h1⟩
  case announce ev _ _ _ v h1 h2 h3 h4 h5 =>
    by_cases hf : SpecFail P S' r.kind ev v
    · exact .inr (.announce h1 (.inr (.inr ⟨v, h2, .inr hf⟩)))
    · exact .inl ⟨_, by exact ⟨rfl, rfl, rfl, rfl⟩, .announce (P := P) h1 h2 h3 h4 hf⟩
  case new h1 h2 h3 => exact .inl ⟨_, ⟨rfl, rfl, rfl, rfl⟩, .new (P := P) h1 h2 h3⟩
  case crash h1 h2 => exact .inl ⟨_, ⟨rfl, rfl, rfl, rfl⟩, .crash (P := P) h1 h2⟩

/-- equal except for the specs -/
def SameButS (c c' : Cfg) : Prop := c'.M = c.M ∧ c'.H = c.H ∧ c'.φ = c.φ

theorem SameButS.app {c c' : Cfg} (h : SameButS c c') {a r e e'} (he : SameEff e e') :
    SameButS (c.app a r e) (c'.app a r e') := by
  obtain ⟨h1, h2, h3⟩ := h
  obtain ⟨h4, h5, h6, h7⟩ := he
  exact ⟨by simp only [Cfg.app, h1, h4, h6], by simp only [Cfg.app, h2, h5], by simp only [Cfg.app, h3, h7]⟩

theorem mstep_to_ns {kd S S' a r e r2} (h : MStep P kd S a r e r2)
    (hn : ∀ s κ d, r.st = .run (s :: κ) d → (∀ e, s ≠ .assertS e) ∧ (∀ e, s ≠ .assumeS e)) :
    ∃ e', SameEff e e' ∧ MStep P.noSpecs kd S' a r e' r2 := by
  cases h with
  | take h h' => exact ⟨_, ⟨rfl, rfl, rfl, rfl⟩, .take (P := P.noSpecs) (go_ns.1 h) h'⟩
  | idle h h' => exact ⟨_, ⟨rfl, rfl, rfl, rfl⟩, .idle (P := P.noSpecs) (go_ns.1 h) h'⟩
  | free h => exact ⟨_, ⟨rfl, rfl, rfl, rfl⟩, .free (P := P.noSpecs) (go_ns.1 h)⟩
  | act h => obtain ⟨e', h1, h2⟩ := act_to_ns (S' := S') h hn; exact ⟨e', h1, .act h2⟩

theorem mstep_of_ns {kd S S' a r e r2} (h : MStep P.noSpecs kd S a r e r2)
    (hn : ∀ s κ d, r.st = .run (s :: κ) d → (∀ e, s ≠ .assertS e) ∧ (∀ e, s ≠ .assumeS e)) :
    (∃ e', SameEff e e' ∧ MStep P kd S' a r e' r2) ∨ CodeErr P kd S' a r := by
  cases h with
  | take h h' => exact .inl ⟨_, ⟨rfl, rfl, rfl, rfl⟩, .take (P := P) (go_ns.2 h) h'⟩
  | idle h h' => exact .inl ⟨_, ⟨rfl, rfl, rfl, rfl⟩, .idle (P := P) (go_ns.2 h) h'⟩
  | free h => exact .inl ⟨_, ⟨rfl, rfl, rfl, rfl⟩, .free (P := P) (go_ns.2 h)⟩
  | act h =>
    rcases act_of_ns (S' := S') h hn with ⟨e', h1, h2⟩ | h
    · exact .inl ⟨e', h1, .act h2⟩
    · exact .inr h

theorem reach_to_ns {c0 : Cfg} (hn : NoLateAssume P.noSpecs c0) {c} (h : (sys P).Reach c0 c) :
    ∃ c', (sys P.noSpecs).Reach c0 c' ∧ SameButS c c' := by
  obtain ⟨n, h⟩ := h
  induction n generalizing c with
  | zero => cases h; exact ⟨c0, ⟨0, .nil _⟩, rfl, rfl, rfl⟩
  | succ n ih =>
    obtain ⟨d, a, r, _, s⟩ := h.unsnoc
    obtain ⟨d', ⟨m, r'⟩, hs⟩ := ih r
    cases s with
    | @net _ t r0 f b' hr0 hb hf =>
      have hs' := hs.app (a := t) (r := { r0 with b := b' }) (e := { flt := some f }) (e' := { flt := some f })
        ⟨rfl, rfl, rfl, rfl⟩
      exact ⟨_, ⟨m+1, r'.snoc trivial (.net (by rw [hs.1]; exact hr0) hb (by rw [hs.2.2]; exact hf))⟩, hs'⟩
    | @mach _ p r0 e r2 hr0 hm hf =>
      have hr1 : d'.M p = some r0 := by rw [hs.1]; exact hr0
      have hkd : d'.kd = d.kd := by funext z; simp only [Cfg.kd, hs.1]
      obtain ⟨e', h1, h2⟩ := mstep_to_ns (S' := d'.S) hm
        (fun s κ m' hst => (hn d' ⟨m, r'⟩ p r0 s κ m' hr1 hst).2)
      refine ⟨_, ⟨m+1, r'.snoc trivial (.mach hr1 (by rw [hkd]; exact h2) (by rw [h1.2.2.2, hs.2.2]; exact hf))⟩,
        hs.app h1⟩

theorem reach_of_ns {c0 : Cfg} (hn : NoLateAssume P.noSpecs c0) {c} (h : (sys P.noSpecs).Reach c0 c) :
    (∃ c', (sys P).Reach c0 c' ∧ SameButS c c') ∨ ∃ c a, (sys P).Reach c0 c ∧ Err P a c := by
  obtain ⟨n, h⟩ := h
  induction n generalizing c with
  | zero => cases h; exact .inl ⟨c0, ⟨0, .nil _⟩, rfl, rfl, rfl⟩
  | succ n ih =>
    obtain ⟨d, a, r, _, s⟩ := h.unsnoc
    rcases ih r with ⟨d', ⟨m, r'⟩, hs⟩ | h
    · cases s with
      | @net _ t r0 f b' hr0 hb hf =>
        have hs' := hs.app (a := t) (r := { r0 with b := b' }) (e := { flt := some f }) (e' := { flt := some f })
          ⟨rfl, rfl, rfl, rfl⟩
        exact .inl ⟨_, ⟨m+1, r'.snoc trivial (.net (by rw [hs.1]; exact hr0) hb (by rw [hs.2.2]; exact hf))⟩, hs'⟩
      | @mach _ p r0 e r2 hr0 hm hf =>
        have hr1 : d'.M p = some r0 := by rw [hs.1]; exact hr0
        have hkd : d'.kd = d.kd := by funext z; simp only [Cfg.kd, hs.1]
        rcases mstep_of_ns (S' := d'.S) hm (fun s κ m' hst => (hn d ⟨n, r⟩ p r0 s κ m' hr0 hst).2) with ⟨e', h1, h2⟩ | h1
        · exact .inl ⟨_, ⟨m+1, r'.snoc trivial (.mach hr1 (by rw [hkd]; exact h2)
            (by rw [h1.2.2.2, hs.2.2]; exact hf))⟩, hs.app h1⟩
        · exact .inr ⟨d', some p, ⟨m, r'⟩, r0, hr1, .code (by rw [hkd]; exact h1)⟩
    · exact .inr h

/-- the same machines, buffers up to order, crashes left; the same operations of each machine in the
same order; nothing about specs or the order of operations of different machines -/
structure LeMachines (P : Prog) (c c' : Cfg) : Prop where
  M : ∀ a, OptEq P (c.M a) (c'.M a)
  H : ∀ a, c'.H.filter (·.src = a) = c.H.filter (·.src = a)
  φ : ∀ f, c.φ f ≤ c'.φ f
  φc : ∀ k, c.φ (.crash k) = c'.φ (.crash k)

/-- **Theorem 2.**  No idle code, no `queue`, no `assume` after a visible operation, no code of machines
that reads specs, and every segment ends.  Then letting each segment (or a prefix of it that ends in a
crash) run without interruption
(1) reaches every quiet configuration of the program, up to `LeMachines`;
(2) fails if and only if the program without its specs fails;
(3) reaches only configurations that the program reaches, up to specs, unless the program fails. -/
theorem theorem2 {c0 : Cfg} (w : WF P c0) (h0 : Quiet c0) (hs : ∀ k, ¬ split P k)
    (hn : NoLateAssume P.noSpecs c0) (hend : SegmentsEnd P.noSpecs c0) :
    (∀ c, (sys P).Reach c0 c → Quiet c → ∃ c', (sysAtomic P.noSpecs).Bigs c0 c' ∧ LeMachines P c c') ∧
    ((∃ c a, (sys P.noSpecs).Reach c0 c ∧ Err P.noSpecs a c) ↔
      ∃ c, (sysAtomic P.noSpecs).Bigs c0 c ∧ (sysAtomic P.noSpecs).BigErr c) ∧
    (∀ c, (sysAtomic P.noSpecs).Bigs c0 c →
      (∃ c', (sys P).Reach c0 c' ∧ SameButS c c') ∨ ∃ c a, (sys P).Reach c0 c ∧ Err P a c) := by
  have w' : WF P.noSpecs c0 := ⟨w.refs, w.fresh, w.fresh', w.putsrc, w.noidle⟩
  obtain ⟨t1, t2, _⟩ := theorem1 w' h0.allStop hend
  have r0 : (sys P.noSpecs).Reach c0 c0 := ⟨0, .nil _⟩
  refine ⟨?_, ?_, ?_⟩
  · intro c h hq
    obtain ⟨d, h1, h2⟩ := reach_to_ns hn h
    have hqd : Quiet d := by intro a r hr; rw [h2.1] at hr; exact hq a r hr
    obtain ⟨c', h3, h4⟩ := t1 d h1 hqd
    refine ⟨c', (bigs_atomic hs h0 hn r0).1 h3, ?_, ?_, ?_, ?_⟩
    · intro a; have := h4.M a; rw [h2.1] at this; exact this
    · intro a; have := h4.Hsrc a; rw [h2.2.1] at this; exact this
    · intro f; have := h4.φ f; rw [h2.2.2] at this; exact this
    · intro k; have := h4.φc k; rw [h2.2.2] at this; exact this
  · rw [show (∃ c a, (sys P.noSpecs).Reach c0 c ∧ Err P.noSpecs a c) ↔ _ from t2]
    constructor
    · rintro ⟨c, b, a, k, d, so, hk, he⟩
      have hc := Reducible.bigs_reach b
      obtain ⟨n, r⟩ := hc
      have hd := Reducible.run_append r (Reducible.solo_run so)
      exact ⟨c, (bigs_atomic hs h0 hn r0).1 b, a, k, d, solo_atomic hs h0 hn so ⟨n, r⟩,
        hk.imp id (fun h h' => h ((stop_iff hs h0 hn hd _).2 h')), he⟩
    · rintro ⟨c, b, a, k, d, so, hk, he⟩
      have b' := (bigs_atomic hs h0 hn r0).2 b
      obtain ⟨n, r⟩ := Reducible.bigs_reach b'
      have so' := solo_atomic' hs h0 hn so ⟨n, r⟩
      have hd := Reducible.run_append r (Reducible.solo_run so')
      exact ⟨c, b', a, k, d, so', hk.imp id (fun h h' => h ((stop_iff hs h0 hn hd _).1 h')), he⟩
  · intro c h
    exact reach_of_ns hn (Reducible.bigs_reach ((bigs_atomic hs h0 hn r0).2 h))

end P
#print axioms P.theorem2
