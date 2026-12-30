/- The commutation facts of C2 for the concrete semantics, and Theorem 1. -/
import PSem.Inst
open Classical Reduction
namespace P
variable {P : Prog}

/-! ### records -/

theorem rec_b {r : Rec} {b} (h : r.b = b) : ({ r with b := b } : Rec) = r := by subst h; rfl
theorem cfg_ext {x y : Cfg} (h1 : x.M = y.M) (h2 : x.S = y.S) (h3 : x.H = y.H) (h4 : x.φ = y.φ) : x = y := by
  cases x; cases y; simp_all
theorem dec_comm {f1 f2 φ} : dec f1 (dec f2 φ) = dec f2 (dec f1 φ) := by
  funext g; unfold dec; by_cases h1 : f1 = some g <;> by_cases h2 : f2 = some g <;> simp [h1, h2]
theorem dec_le {f φ g} : dec f φ g ≤ φ g := by unfold dec; split <;> omega
theorem dec_mono {f φ φ' g} (h : φ g ≤ φ' g) : dec f φ g ≤ dec f φ' g := by unfold dec; split <;> omega
theorem dec_other {f φ g} (h : f ≠ some g) : dec f φ g = φ g := by unfold dec; rw [ite_eq_right h]
theorem dec_congr {f φ φ' g} (h : φ g = φ' g) : dec f φ g = dec f φ' g := by unfold dec; rw [h]

theorem mstep_rel {kd S a r e r2 r'} (h : MStep P kd S a r e r2) (hr : RecEq P r r') :
    ∃ r2', MStep P kd S a r' e r2' ∧ RecEq P r2 r2' := by
  obtain ⟨h1, h2⟩ := hr
  generalize r'.b = b' at h1 h2
  subst h1
  cases h
  case take m r1 b1 h h' =>
    obtain ⟨_, _, h3, h4⟩ := go_b h
    obtain ⟨c', h5, h6⟩ := h'.sim h2
    refine ⟨_, MStep.take (r := { r with b := b' }) (h4 b') h5, rfl, ?_⟩
    simp only [(go_same h).1]; exact h6
  case idle h' h =>
    obtain ⟨_, _, h3, h4⟩ := go_b h
    refine ⟨_, MStep.idle (r := { r with b := b' }) (h4 b') (fun m hm => h' m (h2.mem.2 hm)), rfl, ?_⟩
    rw [(go_same h).1, h3]; exact h2
  case free h =>
    obtain ⟨_, _, h3, h4⟩ := go_b h
    refine ⟨_, .free (h4 b'), rfl, ?_⟩
    rw [(go_same h).1, h3]; exact h2
  case act h =>
    obtain ⟨_, h3⟩ := act_b h
    rcases h3 with ⟨_, _, h4⟩ | ⟨_, h3, h4⟩
    · exact ⟨_, .act (h4 b'), .refl _⟩
    · refine ⟨_, .act (h4 b'), rfl, ?_⟩
      rw [act_kind h, h3]; exact h2

theorem merr_rel {kd S a r r'} (h : MErr P kd S a r) (hr : RecEq P r r') : MErr P kd S a r' := by
  obtain ⟨h1, h2⟩ := hr
  generalize r'.b = b' at h1 h2
  subst h1
  cases h
  case take h3 h4 h5 h6 h7 =>
    obtain ⟨c', h8, _⟩ := h4.sim h2
    exact MErr.take (r := { r with b := b' }) h3 h8 h5 h6 h7
  case code h => exact .code (coderr_b h b')

/-- a fault on the buffer after a right mover can happen before it -/
theorem mstep_net {kd S a r e r1 κ d f b'} (h : MStep P kd S a r e r1) (hs : r1.st = .run κ d)
    (hd : d = .fresh) (hf : NetB f r1.b b') :
    ∃ b'', NetB f r.b b'' ∧ MStep P kd S a { r with b := b'' } e { r1 with b := b' } := by
  subst hd
  cases h
  case take m r1 b1 h h' =>
    obtain ⟨b'', h5, h6⟩ := h'.net hf
    exact ⟨b'', h5, MStep.take (r := { r with b := b'' }) (r' := { r1 with b := b'' }) ((go_b h).2.2.2 _) h6⟩
  case idle h' h => cases h <;> cases hs
  case free h =>
    obtain ⟨_, _, h3, h4⟩ := go_b h
    rw [h3] at hf
    exact ⟨b', hf, .free (h4 b')⟩
  case act h =>
    obtain ⟨_, h3⟩ := act_b h
    rcases h3 with ⟨h3, _⟩ | ⟨_, h3, h4⟩
    · rw [h3] at hs; cases hs
    · rw [h3] at hf; exact ⟨b', hf, .act (h4 b')⟩

/-- a late step can be taken before a message arrives -/
theorem act_unpush {kd S a r e r2 d z} (h : Act P kd S a (pushO d z r) e r2) :
    ∃ r2', Act P kd S a r e r2' ∧ r2 = pushO d z r2' := by
  obtain ⟨h1, h2⟩ := act_b h
  rw [pushO_st] at h1
  have back : ({ pushO d z r with b := r.b } : Rec) = r := by rw [pushO_b]
  rcases h2 with ⟨h2, h3, h4⟩ | ⟨h2, h3, h4⟩
  · refine ⟨r2, by have := h4 r.b; rwa [back] at this, ?_⟩
    unfold pushO; split
    · rw [push_halted h2]; simp
    · rfl
  · refine ⟨{ r2 with b := r.b }, by have := h4 r.b; rwa [back] at this, ?_⟩
    unfold pushO at h3 ⊢; split
    · split
      · next hz =>
        simp only [hz, ite_true] at h3
        rw [push_eq h1] at h3
        rw [push_eq (by exact h2)]; exact (rec_b h3).symm
      · next hz => simp only [hz, ite_false] at h3; rw [← h3]
    · simp only at h3; rw [← h3]

theorem not_idle {a r} (hi : (P.kind r.kind).canIdle = false) (hn : NoIdleSt r.st) :
    ∀ r', ¬ Go P a r .idle r' := by
  intro r' h
  cases h
  case idleReady h1 h2 => rw [((P.kind r.kind).canIdle_ok hi).1] at h2; cases h2
  case idleWait h1 => rw [h1] at hn; cases hn.1

theorem netb_pushO {f b' d z r} (h : NetB f r.b b') :
    ∃ b'', NetB f (pushO d z r).b b'' ∧ ({ pushO d z r with b := b'' } : Rec) = pushO d z { r with b := b' } := by
  unfold pushO; split
  · next m t =>
    split
    · by_cases hs : r.st = .halted
      · rw [push_halted hs, push_halted (by exact hs)]; exact ⟨b', h, rfl⟩
      · rw [push_eq hs, push_eq (by exact hs)]; exact ⟨_, h.append [m], rfl⟩
    · exact ⟨b', h, rfl⟩
  · exact ⟨b', h, rfl⟩

theorem netb_not_crash {f b b'} (h : NetB f b b') : ∀ k, f ≠ .crash k := by
  intro k e; cases h <;> cases e

/-! ### phases -/

theorem phaseR_congr {kd kd' : Addr → Option Kind} {a r r'} (hst : r'.st = r.st) (hσ : r'.σ = r.σ)
    (hk : r'.kind = r.kind) (he : ∀ z k, kd z = some k → kd' z = some k) (hr : RefsIn kd r)
    (ha : (kd a).isSome) : phaseR P kd' a r' = phaseR P kd a r := by
  have : ∀ s d, StopAt P kd' a r' s d ↔ StopAt P kd a r s d := by
    intro s d
    unfold StopAt
    have : Visible P kd' a r' s ↔ Visible P kd a r s := by
      cases s <;> simp only [Visible, hk, hσ]
      case send et ev e =>
        constructor
        · rintro (h | h | ⟨t, p, k, h1, h2, h3⟩)
          · exact .inl h
          · exact .inr (.inl h)
          · exact .inr (.inr ⟨t, p, k, h1, kd_ext he h2 (expr_target hr ha h1), h3⟩)
        · rintro (h | h | ⟨t, p, k, h1, h2, h3⟩)
          · exact .inl h
          · exact .inr (.inl h)
          · exact .inr (.inr ⟨t, p, k, h1, he _ _ h2, h3⟩)
    rw [this]
  unfold phaseR; rw [hst]
  split
  · simp only [this]
  · rfl
  · rfl

theorem phase_some {c : Cfg} {a r} (h : c.M a = some r) : phase P (some a) c = phaseR P c.kd a r := by
  simp only [phase, h]

theorem phaseR_new {kd a k v d} : phaseR P kd a (pushO d a (mkNew P k v)) = .stop := by
  unfold phaseR; rw [pushO_st]
  rcases mkNew_st (P := P) (k := k) (v := v) with h | h <;> rw [h]

theorem WF.refsIn {c : Cfg} (w : WF P c) {a r} (h : c.M a = some r) : RefsIn c.kd r :=
  fun x hx => w.refs a r h x (.inl hx)

theorem phase_other {c d : Cfg} {a b} (w : WF P c) (h : Step P a c d) (hab : b ≠ a) :
    phase P b d = phase P b c := by
  cases b with
  | none => rfl
  | some q =>
  cases h
  case net t r f b' hb hr hf =>
    have hk : (c.app t { r with b := b' } { flt := some f }).kd = c.kd := app_kd_eq hr rfl rfl
    by_cases hq : q = t
    · subst hq
      rw [phase_some hr, phase_some app_self, hk]; rfl
    · cases h0 : c.M q with
      | some r0 => rw [phase_some h0, phase_some (app_other hq (by simp) h0), hk]; rfl
      | none => simp only [phase, Cfg.app, hq, ite_false, newAt, h0, Option.map]
  case mach p r e r2 hr h hf =>
    have fa := facts w hr h
    have hq : q ≠ p := fun h => hab (by rw [h])
    have ext := app_kd (c := c) (r1 := r2) (e := e) hr fa.kind (fun n rn h => (fa.newfresh n rn h).1)
    cases h0 : c.M q with
    | some r0 =>
      rw [phase_some h0, phase_some (app_other hq
        (fun rn h => by rw [(fa.newfresh q rn h).1] at h0; cases h0) h0)]
      exact phaseR_congr (by simp) (by simp) (by simp) ext (w.refsIn h0) (by rw [kd_some h0]; rfl)
    | none =>
      have : phase P (some q) c = .stop := by simp only [phase, h0]
      rw [this]
      cases h' : (c.app p r2 e).M q with
      | none => simp only [phase, h']
      | some r' =>
        rw [phase_some h']
        obtain ⟨r1, h1, h7 | h7 | h7⟩ := app_at h'
        · exact absurd h7.1 hq
        · obtain ⟨_, _, k, v, h10, _⟩ := (mstep_has h).2.2.1 q r1 h7.2
          rw [h1, h10]; exact phaseR_new
        · rw [h0] at h7; cases h7.2.2

theorem phase_late {c : Cfg} {a} (h : (sys P).Late a c) :
    ∃ p r d, a = some p ∧ c.M p = some r ∧ Mid P c.kd p r d ∧ d ≠ .fresh ∧ (phase P a c = d.phase) := by
  have hn : phase P a c ≠ .stop := Reducible.late_ne h
  cases a with
  | none => exact absurd rfl hn
  | some p =>
    cases hr : c.M p with
    | none => simp [phase, hr] at hn
    | some r =>
      rw [phase_some hr] at hn
      obtain ⟨d, h1, h2⟩ := (phaseR_iff hn).1 rfl
      refine ⟨p, r, d, rfl, hr, h1, ?_, by rw [phase_some hr, h2]⟩
      rintro rfl
      have h : phase P (some p) c = .tent ∨ phase P (some p) c = .post := h
      rw [phase_some hr, ← h2] at h; simp [Mode.phase] at h

/-- a machine that is in an undoable part after its step did nothing visible -/
theorem undoable_step {c d : Cfg} {a} (h : Step P a c d) (hu : (sys P).Undoable a d) :
    ∃ p r r2 κ m, a = some p ∧ c.M p = some r ∧ d = c.app p r2 {} ∧ MStep P c.kd c.S p r {} r2 ∧
      r2.st = .run κ m ∧ m ≠ .done ∧ phase P a d = m.phase := by
  have hu : phase P a d = .pre ∨ phase P a d = .tent := hu
  cases h with
  | net => rcases hu with h | h <;> cases h
  | @mach _ p r e r2 hr h hf =>
    rw [phase_some app_self] at hu
    have hn : phaseR P (c.app p r2 e).kd p (pushO e.del p r2) ≠ .stop := by
      rcases hu with h | h <;> rw [h] <;> simp
    obtain ⟨m, ⟨κ, h1, _⟩, h2⟩ := (phaseR_iff hn).1 rfl
    rw [pushO_st] at h1
    have hm : m ≠ .done := by rintro rfl; rw [← h2] at hu; simp [Mode.phase] at hu
    have he := (quiet_step h h1 hm).1
    subst he
    exact ⟨p, r, r2, κ, m, rfl, hr, rfl, h, h1, hm, by rw [phase_some app_self, h2]⟩

theorem app_same1 {c : Cfg} {p r r2 f} {e : Eff} :
    (c.app p r { flt := some f }).app p r2 e =
      { (c.app p r2 e) with φ := dec e.flt (dec (some f) c.φ) } := by
  simp only [Cfg.app, List.append_nil, id]
  congr 1
  funext z
  by_cases hz : z = p
  · simp [hz]
  · simp only [hz, ite_false, newAt]
    cases c.M z <;> rfl

theorem app_same2 {c : Cfg} {p r1 r2 f} {e : Eff} :
    ((c.app p r1 e).app p r2 { flt := some f }).M = fun z => if z = p then some r2 else (c.app p r1 e).M z := by
  funext z
  show Option.map _ _ = _
  by_cases hz : z = p
  · simp [hz, pushO]
  · simp only [hz, ite_false, newAt]
    show Option.map (fun r => r) _ = _
    simp

/-! ### the moves -/

theorem move_right {c d d2 : Cfg} {a b} (w : WF P c) (h : Step P a c d) (hp : phase P a d = .pre)
    (hab : b ≠ a) (h2 : Step P b d d2) :
    ∃ d' e', Step P b c d' ∧ Step P a d' e' ∧ Le P d2 e' := by
  obtain ⟨p, r, r1, κ, m, rfl, hr, rfl, hm, hs, hmd, hph⟩ := undoable_step h (.inl hp)
  have hfr : m = .fresh := by rw [hp] at hph; cases m <;> simp [Mode.phase] at hph ⊢
  subst hfr
  have fa := facts w hr hm
  have indep := (quiet_step hm hs (by simp)).2.2.2.2.2
  have hkd : (c.app p r1 {}).kd = c.kd := app_kd_eq hr fa.kind rfl
  have hni : ∀ κ', r1.st ≠ .run κ' .idle := by intro κ' h; rw [hs] at h; cases h
  cases h2 with
  | @mach _ q rq e2 r2 hrq h2 hf =>
    have hqp : q ≠ p := fun h => hab (by rw [h])
    have hq0 : c.M q = some rq := by
      obtain ⟨r0, h0, h7 | h7 | h7⟩ := app_at hrq
      · exact absurd h7.1 hqp
      · cases h7.2
      · rw [h0]; exact h7.2.2
    rw [hkd] at h2
    have h2' : MStep P c.kd c.S q rq e2 r2 := h2
    have fb := facts w hq0 h2'
    refine ⟨c.app q r2 e2, _, .mach hq0 h2' hf,
      .mach (app_other (Ne.symm hqp) (fun rn h => by rw [(fb.newfresh p rn h).1] at hr; cases hr) hr)
        (mstep_pushO (indep _ _) e2.del p (fun _ => .inl hni)) (by simp), ?_⟩
    exact app_comm (e1 := {}) (Ne.symm hqp) (by rw [kd_some hr, fa.kind]) (by rw [kd_some hq0, fb.kind])
      (by simp) (fun n rn h => ⟨fun h' => (by have h8 := (fb.newfresh n rn h).1; rw [h', hr] at h8; cases h8),
        (fb.newfresh n rn h).2.1, by simp⟩) (by simp) (fun _ => rfl) (by simp) (.inl (by simp)) (by simp)
  | @net _ t rt f b' hrt hb hf =>
    by_cases htp : t = p
    · subst htp
      rw [app_self] at hrt; cases hrt
      obtain ⟨b'', h5, h6⟩ := mstep_net (indep c.kd c.S) hs rfl hb
      refine ⟨_, _, .net hr h5 hf, .mach (r' := { r1 with b := b' }) app_self
        (by rw [app_kd_eq (r1 := { r with b := b'' }) hr rfl rfl]; exact h6) (by simp), ?_⟩
      have : (c.app t r1 {}).app t { r1 with b := b' } { flt := some f } =
          (c.app t { r with b := b'' } { flt := some f }).app t { r1 with b := b' } {} := by
        rw [app_same1]
        refine cfg_ext ?_ rfl ?_ rfl
        · rw [app_same2]; funext z
          by_cases hz : z = t
          · simp [Cfg.app, hz, pushO]
          · simp [Cfg.app, hz]
        · simp [Cfg.app]
      show Le P ((c.app t r1 {}).app t { r1 with b := b' } { flt := some f }) _
      rw [this]; exact Le.refl _
    · have hq0 : c.M t = some rt := by
        obtain ⟨r0, h0, h7 | h7 | h7⟩ := app_at hrt
        · exact absurd h7.1 htp
        · cases h7.2
        · rw [h0]; exact h7.2.2
      refine ⟨_, _, .net hq0 hb hf, .mach (app_other (Ne.symm htp) (by simp) hr)
        (indep _ _) (by simp), ?_⟩
      exact app_comm (e1 := {}) (e2 := { flt := some f }) (r2 := { rt with b := b' }) (Ne.symm htp)
        (by rw [kd_some hr, fa.kind]) (by rw [kd_some hq0]) (by simp) (by simp) (by simp)
        (fun _ => rfl) (by simp) (.inl (by simp)) (by simp)

theorem fault_swap {φ : Fault → Nat} {f1 f2 : Option Fault} (h1 : ∀ f, f1 = some f → 0 < φ f)
    (h2 : ∀ f, f2 = some f → 0 < dec f1 φ f) :
    (∀ f, f2 = some f → 0 < φ f) ∧ (∀ f, f1 = some f → 0 < dec f2 φ f) := by
  constructor
  · intro f hf; have := h2 f hf; unfold dec at this; split at this <;> omega
  · intro f hf
    have h3 := h1 f hf
    unfold dec; split
    · next h => have := h2 f h; unfold dec at this; rw [hf] at this; simpa using this
    · exact h3

theorem move_left {c c1 d : Cfg} {a b} (w : WF P c) (hl : (sys P).Late a c) (hab : b ≠ a)
    (h1 : Step P b c c1) (h2 : Step P a c1 d) :
    ∃ c', Step P a c c' ∧ (Le P d c' ∨ ∃ d', Step P b c' d' ∧ Le P d d') := by
  have hl1 : (sys P).Late a c1 := by
    unfold Sys.Late at hl ⊢
    have : (sys P).phase a c1 = (sys P).phase a c := phase_other w h1 (Ne.symm hab)
    rw [this]; exact hl
  obtain ⟨p, r, m, rfl, hr, -, -, -⟩ := phase_late hl
  obtain ⟨_, ry, m, e, hry, hmid, hm, -⟩ := phase_late hl1
  cases e
  have hself : (c.kd p).isSome := by rw [kd_some hr]; rfl
  cases h2 with
  | @mach _ _ ry' e2 r2 hry' h2 hf2 =>
  rw [hry] at hry'; cases hry'
  cases h1 with
  | @mach _ q rq e1 r1 hrq h1 hf1 =>
    have hpq : p ≠ q := fun h => hab (by rw [h])
    have fb := facts w hrq h1
    have hn1 : ∀ rn, e1.new ≠ some (p, rn) := fun rn h => by rw [(fb.newfresh p rn h).1] at hr; cases hr
    rw [app_other hpq hn1 hr] at hry; cases hry
    obtain ⟨hact, hle⟩ := late_step (kd := c.kd) (S := c.S) h2 hmid hm
      (app_kd hrq fb.kind (fun n rn h => (fb.newfresh n rn h).1))
      (fun x hx => w.refsIn hr x (by simpa using hx)) hself
    obtain ⟨r2', hact', rfl⟩ := act_unpush hact
    have fa := facts w hr (.act hact')
    obtain ⟨hf3, hf4⟩ := fault_swap hf1 hf2
    have hn2 : ∀ rn, e2.new ≠ some (q, rn) := fun rn h => by rw [(fa.newfresh q rn h).1] at hrq; cases hrq
    refine ⟨c.app p r2' e2, .mach hr (.act hact') hf3, .inr ⟨_, .mach (app_other (Ne.symm hpq) hn2 hrq)
      (mstep_pushO (r2 := r1) ?_ e2.del q ?_) hf4, ?_⟩⟩
    · have : (c.app p r2' e2).S = c.S := by simp only [Cfg.app, hle.sp, id]
      rw [this]
      exact mstep_kd h1 (app_kd hr fa.kind (fun n rn h => (fa.newfresh n rn h).1))
    · rintro ⟨m, hm⟩
      obtain ⟨k, hk, hs⟩ := hle.del m q hm
      rw [kd_some hrq] at hk; cases hk
      refine .inr (not_idle ?_ (w.noidle q rq hrq ?_)) <;>
      · cases h : (P.kind rq.kind).canIdle with
        | false => rfl
        | true => exact absurd (.inr h) hs
    · refine app_comm (Ne.symm hpq) (by rw [kd_some hrq, fb.kind]) (by rw [kd_some hr, fa.kind]) ?_ ?_ ?_
        (by intro S; rw [hle.sp]; rfl) ?_ (.inr hle.hist) ?_
      · intro n rn h
        refine ⟨(fb.newfresh n rn h).2.1, fun h' => hn1 rn (h' ▸ h), ?_⟩
        rintro m t h' rfl
        obtain ⟨k, hk⟩ := (fa.del m t h').2
        simp [Cfg.kd, (fb.newfresh t rn h).1] at hk
      · intro n rn h
        refine ⟨fun h' => hn2 rn (h' ▸ h), (fa.newfresh n rn h).2.1, ?_⟩
        rintro m t h' rfl
        obtain ⟨k, hk⟩ := (fb.del m t h').2
        simp [Cfg.kd, (fa.newfresh t rn h).1] at hk
      · intro n rn n' rn' h h' e
        rw [(fb.newfresh n rn h).2.2, (fa.newfresh n' rn' h').2.2] at e
        simp at e; exact hpq e.2.symm
      · intro m1 m2 z h h'
        refine ⟨by rw [(fb.del _ _ h).1, (fa.del _ _ h').1]; exact Ne.symm hpq, ?_⟩
        intro k hk hq
        obtain ⟨k', hk', hs⟩ := hle.del m2 z h'
        rw [hk] at hk'; cases hk'; exact hs (.inl hq)
      · intro x hx y hy
        rw [fb.hist x hx, fa.hist y hy]; exact Ne.symm hpq
  | @net _ t rt f b' hrt hb hf1 =>
    have hf1' : ∀ g, some f = some g → 0 < c.φ g := by intro g h; cases h; exact hf1
    obtain ⟨hf3, hf4⟩ := fault_swap hf1' hf2
    have hkd : (c.app t { rt with b := b' } { flt := some f }).kd = c.kd := app_kd_eq hrt rfl rfl
    by_cases htp : t = p
    · subst htp
      rw [app_self] at hry; cases hry
      rw [hr] at hrt; cases hrt
      obtain ⟨hact, hle⟩ := late_step (kd := c.kd) (S := c.S) h2 hmid hm
        (by rw [hkd]; exact fun _ _ h => h) (fun x hx => w.refsIn hr x hx) hself
      obtain ⟨_, h4⟩ := act_b hact
      rcases h4 with ⟨h4, h5, h6⟩ | ⟨h4, h5, h6⟩
      · -- the message fault is superfluous: the machine halts
        refine ⟨c.app t r2 e2, .mach hr (.act (h6 r.b)) hf3, .inl ?_⟩
        rw [app_same1]
        refine ⟨fun z => OptEq.refl _, rfl, rfl, fun _ => rfl, ?_, ?_⟩
        · intro g; exact dec_mono dec_le
        · intro k
          refine dec_congr (dec_other ?_)
          intro h; cases h; exact netb_not_crash hb k rfl
      · have h7 := h6 r.b
        refine ⟨c.app t { r2 with b := r.b } e2, .mach hr (.act h7) hf3, .inr ?_⟩
        have hb' : NetB f ({ r2 with b := r.b } : Rec).b b' := hb
        obtain ⟨b'', h8, h9⟩ := netb_pushO (d := e2.del) (z := t) hb'
        refine ⟨_, .net app_self h8 (hf4 f rfl), ?_⟩
        rw [h9, app_same1]
        have hr2 : ({ ({ r2 with b := r.b } : Rec) with b := b' } : Rec) = r2 := by
          exact rec_b h5
        rw [hr2]
        refine ⟨?_, rfl, ?_, ?_, ?_, ?_⟩
        · intro z
          show OptEq P _ _
          rw [app_same2]
          by_cases hz : z = t
          · simp [hz, Cfg.app]; exact RecEq.refl _
          · simp only [Cfg.app, hz, ite_false]; exact OptEq.refl _
        · simp [Cfg.app]
        · intro a; simp [Cfg.app]
        · intro g; exact Nat.le_of_eq (congrFun dec_comm g)
        · intro k; exact congrFun dec_comm _
    · rw [app_other (Ne.symm htp) (by simp) hr] at hry; cases hry
      have h2 : MStep P (c.app t { rt with b := b' } { flt := some f }).kd
        (c.app t { rt with b := b' } { flt := some f }).S p r e2 r2 := h2
      have hmid : Mid P (c.app t { rt with b := b' } { flt := some f }).kd p r m := hmid
      obtain ⟨hact, hle⟩ := late_step (kd := c.kd) (S := c.S) h2 hmid hm
        (by rw [hkd]; exact fun _ _ h => h) (fun x hx => w.refsIn hr x hx) hself
      have fa := facts w hr (.act hact)
      have hn2 : ∀ rn, e2.new ≠ some (t, rn) := fun rn h => by rw [(fa.newfresh t rn h).1] at hrt; cases hrt
      obtain ⟨b'', h8, h9⟩ := netb_pushO (d := e2.del) (z := t) hb
      refine ⟨c.app p r2 e2, .mach hr (.act hact) hf3, .inr ⟨_, .net (app_other htp hn2 hrt) h8 (hf4 f rfl), ?_⟩⟩
      rw [h9]
      exact app_comm (e1 := { flt := some f }) htp (by rw [kd_some hrt]) (by rw [kd_some hr, fa.kind])
        (by simp) (fun n rn h => ⟨fun h' => hn2 rn (h' ▸ h), (fa.newfresh n rn h).2.1, by simp⟩) (by simp)
        (by intro S; rfl) (by simp) (.inl (by simp)) (by simp)

end P
